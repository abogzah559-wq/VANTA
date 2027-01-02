//! The gallery, its player and the capture panel (`05` C8), with captures,
//! pictures and a PC made up by the test: nothing is read from the user's
//! own videos, no recorder is asked, and the gallery's window is off the
//! screen. One test plays a video Windows' encoder made here, without a
//! sound.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/video.rs"]
mod video;

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use vanta::home::capture_files::{Drive, There as Room};
use vanta::home::capture_player::Read;
use vanta::home::capture_sources::{Screen, There};
use vanta::home::capture_timeline::SECOND;
use vanta::home::capture_video::{self, Pc};
use vanta::home::{
    capture_files, capture_frames, capture_gallery as gallery, capture_panel as panel,
    capture_player, capture_shelf, capture_sources, widgets_panel,
};
use vanta::i18n::{set_language, tr};
use vanta::recorder::State;
use vanta::recorder_host::{self, Status};
use vanta::report;
use vanta_capture::codec::Able;
use vanta_capture::names::What;
use vanta_capture::shelf::Shot;
use vanta_core::settings::Settings;
use vanta_ui::access::Snapshot;
use vanta_ui::input::Event;
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::widgets::{Access, Checked, Role, Widget};
use vanta_ui::window::Window;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, SendMessageW, WDA_EXCLUDEFROMCAPTURE, WM_KEYDOWN, WM_KEYUP,
};

const VK_RETURN: u16 = 0x0D;
const VK_ESCAPE: u16 = 0x1B;
const VK_SPACE: u16 = 0x20;
const VK_END: u16 = 0x23;
const VK_HOME: u16 = 0x24;
const VK_LEFT: u16 = 0x25;
const VK_RIGHT: u16 = 0x27;
const VK_DOWN: u16 = 0x28;

fn wait(ui: &Rc<Ui>, ms: u64) {
    ui.run_until(|| false, Duration::from_millis(ms)).unwrap();
}

fn settle(ui: &Rc<Ui>) {
    wait(ui, 80);
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(3))
        .unwrap();
    wait(ui, 60);
}

fn key(window: &Window, vk: u16) {
    let hwnd = window.hwnd().unwrap();
    // SAFETY: messages to this thread's window, handled before the calls
    // return.
    unsafe {
        SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk.into())), Some(LPARAM(1)));
        let up = LPARAM(0xC000_0001_u32 as i32 as isize);
        SendMessageW(hwnd, WM_KEYUP, Some(WPARAM(vk.into())), Some(up));
    }
}

fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    since.as_secs()
}

/// A capture saved `ago` seconds ago.
fn shot(name: &str, what: What, ago: u64, mb: u64) -> Shot {
    let game = name.split(" 2026").next().unwrap();
    Shot {
        path: PathBuf::from(format!(r"D:\Videos\VANTA\{game}\{name}")),
        what,
        made: now() - ago,
        size: mb << 20,
        favourite: false,
    }
}

const DAY: u64 = 86_400;

/// Two clips and a screenshot of one game, and older ones.
fn shots() -> Vec<Shot> {
    let mut all = vec![
        shot("Ride 2026-12-24 21-30-05 Clip.mp4", What::Clip, 5, 84),
        shot("Ride 2026-12-24 21-10-44 Clip.mp4", What::Clip, 4, 61),
        shot(
            "Ride 2026-12-24 20-58-12 Screenshot.png",
            What::Screenshot,
            3,
            2,
        ),
        shot(
            "Nightfall 2026-12-20 23-02-40 Recording.mp4",
            What::Recording,
            4 * DAY,
            2310,
        ),
        shot(
            "Nightfall 2026-12-20 22-17-09 Clip.mp4",
            What::Clip,
            4 * DAY + 60,
            96,
        ),
        shot(
            "Desktop 2026-12-18 10-05-31 Screenshot.png",
            What::Screenshot,
            6 * DAY,
            1,
        ),
    ];
    all[4].favourite = true;
    all
}

/// A made-up scene of a game: a sky, a sun and hills, other for each file
/// and moment.
fn scene(file: &Path, frame: Option<usize>) -> Pixels {
    let name = file.file_name().unwrap().to_string_lossy();
    let seed: u32 = name.bytes().map(u32::from).sum();
    let hue = seed % 5;
    let at = frame.unwrap_or(9) as f32;
    // The picture that is played is as sharp as a video, for the design
    // gate's pictures.
    let k = if frame.is_none() && SHARP.with(Cell::get) {
        4
    } else {
        1
    };
    let (width, height) = (320 * k, 180 * k);
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    let skies = [
        ([88.0, 58.0, 36.0], [196.0, 142.0, 96.0]),
        ([92.0, 40.0, 60.0], [160.0, 132.0, 226.0]),
        ([70.0, 66.0, 20.0], [186.0, 196.0, 120.0]),
        ([40.0, 34.0, 70.0], [120.0, 150.0, 240.0]),
        ([110.0, 70.0, 24.0], [232.0, 190.0, 130.0]),
    ];
    let (top, low) = skies[hue as usize];
    let sun = (60.0 + at * 9.0, 62.0 - at * 1.4);
    for y in 0..height {
        for x in 0..width {
            let (fx, fy) = (x as f32 / k as f32, y as f32 / k as f32);
            let t = fy / 180.0;
            let mut c = [0, 1, 2].map(|i| top[i] + (low[i] - top[i]) * t);
            let away = ((fx - sun.0).powi(2) + (fy - sun.1).powi(2)).sqrt();
            if away < 15.0 {
                c = [210.0, 236.0, 255.0];
            }
            let far = 104.0 + 13.0 * ((fx + at * 3.0) / 41.0 + hue as f32).sin();
            let near = 132.0 + 17.0 * ((fx + at * 9.0) / 63.0).sin();
            if fy > far {
                c = top.map(|v| v * 0.62);
            }
            if fy > near {
                c = top.map(|v| v * 0.34);
            }
            bgra.extend(c.map(|v| v as u8));
            bgra.push(255);
        }
    }
    Pixels {
        width,
        height,
        bgra,
    }
}

thread_local! {
    static SHARP: Cell<bool> = const { Cell::new(false) };
}

struct Lab {
    dir: PathBuf,
    before: Option<std::ffi::OsString>,
    ui: Rc<Ui>,
}

impl Lab {
    fn new(what: &str, change: impl FnOnce(&mut Settings)) -> Lab {
        let dir = std::env::temp_dir().join(format!("vanta-shown-{what}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let before = std::env::var_os("VANTA_DATA_DIR");
        std::env::set_var("VANTA_DATA_DIR", &dir);
        let mut s = Settings::default();
        s.appearance = "dark".into();
        s.capture_replay = true;
        change(&mut s);
        vanta_core::settings::persist_settings(&dir, &s).unwrap();
        set_language("en");
        gallery::place_at(Some(common::offscreen()));
        widgets_panel::use_work_area(Some(common::offscreen_work()));
        capture_shelf::use_fake(Some(shots()));
        capture_frames::use_fake(Some(Rc::new(scene)));
        capture_player::use_fake(Some(Rc::new(|file: &Path| {
            if vanta_capture::shot::is_picture(file) {
                let p = scene(file, None);
                Read::Picture(p.width, p.height, p.bgra)
            } else {
                Read::Video {
                    long: 45 * SECOND,
                    marks: vec![12 * SECOND, 31 * SECOND],
                }
            }
        })));
        capture_video::use_fake(Some(Pc {
            has: vec![Able::parse("h264").unwrap()],
            size: (2560, 1440),
            part: false,
            refresh: 144,
            bright: false,
        }));
        capture_files::use_fake(Some(Drive {
            videos: r"D:\Videos".into(),
            is: Room::Free(212 << 30),
        }));
        capture_sources::use_fake(Some(There {
            screens: vec![Screen {
                name: r"\\.\DISPLAY1".into(),
                number: 1,
                line: "1. Studio, 2560 × 1440 (main)".into(),
            }],
            windows: vec![(0x51, "Ride".into()), (0x52, "Letters".into())],
        }));
        recorder_host::use_fake(Some(Status {
            state: State::Keeping,
            ..Status::default()
        }));
        recorder_host::use_fake_levels(Some([0.62, 0.35]));
        let ui = Ui::new().unwrap();
        ui.motion().force_reduced(Some(true));
        Lab { dir, before, ui }
    }

    fn stored(&self) -> Settings {
        vanta_core::settings::load_settings(&self.dir)
    }

    fn open_gallery(&self) -> Window {
        gallery::open(None).unwrap();
        settle(&self.ui);
        gallery::window().unwrap()
    }

    fn open_panel(&self) -> Window {
        panel::toggle().unwrap();
        settle(&self.ui);
        panel::window().unwrap()
    }

    /// `vk` pressed on what is named `name` in the gallery.
    fn press(&self, role: Role, name: &str, vk: u16) {
        press_in(
            &self.ui,
            &gallery::window().unwrap(),
            gallery::snapshot,
            (role, name),
            vk,
        );
    }

    fn press_panel(&self, role: Role, name: &str, vk: u16) {
        press_in(
            &self.ui,
            &panel::window().unwrap(),
            panel::snapshot,
            (role, name),
            vk,
        );
    }
}

fn press_in(
    ui: &Rc<Ui>,
    window: &Window,
    snapshot: fn() -> Option<Snapshot>,
    (role, name): (Role, &str),
    vk: u16,
) {
    let a = find(snapshot(), role, name).unwrap_or_else(|| panic!("no {role:?} named {name}"));
    window.focus(Some(a.node), Some(true));
    settle(ui);
    key(window, vk);
    settle(ui);
}

impl Drop for Lab {
    fn drop(&mut self) {
        panel::close();
        gallery::close();
        wait(&self.ui, 100);
        gallery::place_at(None);
        gallery::picture_in(None);
        panel::picture_in(None);
        capture_shelf::use_fake(None);
        capture_frames::use_fake(None);
        capture_player::use_fake(None);
        capture_video::use_fake(None);
        capture_files::use_fake(None);
        capture_sources::use_fake(None);
        recorder_host::use_fake(None);
        recorder_host::use_fake_levels(None);
        set_language("en");
        match self.before.take() {
            Some(v) => std::env::set_var("VANTA_DATA_DIR", v),
            None => std::env::remove_var("VANTA_DATA_DIR"),
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn all(of: Option<Snapshot>) -> Vec<Access> {
    let of = of.expect("it is shown");
    of.elements.into_iter().map(|e| e.access).collect()
}

fn find(of: Option<Snapshot>, role: Role, name: &str) -> Option<Access> {
    let mut all = all(of).into_iter();
    all.find(|a| a.role == role && a.name == name)
}

fn says(of: Option<Snapshot>, words: &str) -> bool {
    all(of).iter().any(|a| a.name.contains(words))
}

/// Whether something is described with `words`.
fn described(of: Option<Snapshot>, words: &str) -> bool {
    all(of).iter().any(|a| a.description.contains(words))
}

fn headings() -> Vec<String> {
    let all = all(gallery::snapshot()).into_iter();
    all.filter(|a| a.role == Role::Heading)
        .map(|a| a.name)
        .collect()
}

#[test]
fn the_gallery_has_them_by_game_and_day_and_narrows_them() {
    let _only = common::exclusive();
    let lab = Lab::new("grid", |_| {});
    lab.open_gallery();
    assert_eq!(headings(), ["Ride", "Nightfall", "Desktop"]);
    assert!(says(gallery::snapshot(), "Today"));
    assert_eq!(gallery::tiles().len(), 6);
    // Of one game and day the newest first.
    let names: Vec<_> = gallery::tiles().iter().map(|t| t.shot.what).collect();
    assert_eq!(names[..3], [What::Screenshot, What::Clip, What::Clip]);

    lab.press(Role::ToggleButton, "Screenshots", VK_SPACE);
    assert_eq!(gallery::tiles().len(), 2);
    lab.press(Role::ToggleButton, "Favourites", VK_SPACE);
    assert!(gallery::tiles().is_empty());
    assert!(says(gallery::snapshot(), "Nothing here is of that kind."));
    lab.press(Role::Button, "Show everything", VK_RETURN);
    assert_eq!(gallery::tiles().len(), 6);

    // Saved anew, it shows it without being asked.
    let mut more = shots();
    more.push(shot("Ride 2026-12-24 21-40-00 Clip.mp4", What::Clip, 0, 40));
    capture_shelf::use_fake(Some(more));
    gallery::listed_again();
    settle(&lab.ui);
    assert_eq!(gallery::tiles().len(), 7);
}

#[test]
fn nothing_captured_yet_is_said_with_the_way_to_the_panel() {
    let _only = common::exclusive();
    let lab = Lab::new("empty", |_| {});
    capture_shelf::use_fake(Some(Vec::new()));
    lab.open_gallery();
    assert!(says(gallery::snapshot(), "What you capture shows here."));
    lab.press(Role::Button, "Open the capture panel", VK_RETURN);
    assert!(panel::is_open());
    // Alt+Z with the panel in front brings the gallery there; again, it
    // goes.
    gallery::toggle().unwrap();
    wait(&lab.ui, 100);
    assert!(gallery::is_open());
    gallery::close();
    assert!(!gallery::is_open());
}

/// Before the first capture its folder is not there: the button did
/// nothing.
#[test]
fn the_folder_opens_before_anything_is_in_it() {
    let _only = common::exclusive();
    let lab = Lab::new("folder", |_| {});
    capture_files::use_fake(Some(Drive {
        videos: lab.dir.join("Videos"),
        is: Room::Free(212 << 30),
    }));
    let (told, shown) = std::sync::mpsc::channel();
    report::use_shower(Some(std::sync::Arc::new(move |p: &Path| {
        let _ = told.send(p.to_path_buf());
    })));
    lab.open_gallery();
    lab.press(Role::Button, "Open the folder", VK_RETURN);
    report::use_shower(None);
    assert_eq!(shown.try_recv().ok().as_ref(), Some(&lab.dir));
}

#[test]
fn a_capture_opens_in_the_player_and_the_keys_lead_back_to_it() {
    let _only = common::exclusive();
    let lab = Lab::new("player", |_| {});
    let window = lab.open_gallery();
    let tile = gallery::tiles()[1].clone();
    window.focus(Some(tile.tile.node()), Some(true));
    key(&window, VK_RETURN);
    settle(&lab.ui);
    let player = gallery::player().expect("it plays");
    assert_eq!(player.shot(), &tile.shot);
    let at = |name: &str| {
        let a = find(gallery::snapshot(), Role::Slider, name).unwrap();
        a.range.unwrap().value
    };
    assert_eq!(at("Position"), 0.0);
    let timeline = player.timeline().unwrap().clone();
    window.focus(Some(timeline.nodes()[0]), Some(true));
    key(&window, VK_RIGHT);
    assert!(at("Position") > 0.0);
    key(&window, VK_END);
    assert_eq!(at("Position"), 45.0);
    key(&window, VK_HOME);
    assert_eq!(at("Position"), 0.0);
    // Space plays, on the timeline too.
    key(&window, VK_SPACE);
    assert!(player.plays());
    key(&window, VK_SPACE);
    assert!(!player.plays());

    // A part: its two ends are sliders of their own, and never cross.
    assert!(find(gallery::snapshot(), Role::Slider, "Beginning of the part").is_none());
    lab.press(Role::Button, "Trim", VK_RETURN);
    assert!(player.trims());
    let (from, until) = timeline.part().unwrap();
    assert!(0 <= from && from < until && until <= 45 * SECOND);
    window.focus(Some(timeline.nodes()[1]), Some(true));
    key(&window, VK_HOME);
    assert_eq!(at("Beginning of the part"), 0.0);
    window.focus(Some(timeline.nodes()[2]), Some(true));
    key(&window, VK_END);
    assert_eq!(at("End of the part"), 45.0);
    key(&window, VK_LEFT);
    assert!(at("End of the part") < 45.0);
    assert!(says(gallery::snapshot(), ", from "));
    // The line is at the handle that was moved, not a step behind it.
    let [line, from, until] = timeline.places().unwrap();
    assert!((line - until).abs() < 1.0, "{line} and {until}");
    assert!(from < until);
    assert!(find(gallery::snapshot(), Role::Button, "Save the part").is_some());

    // Escape gives the trim up, and then goes back to the tile.
    key(&window, VK_ESCAPE);
    settle(&lab.ui);
    assert!(gallery::player().is_some_and(|p| !p.trims()));
    key(&window, VK_ESCAPE);
    settle(&lab.ui);
    assert!(gallery::player().is_none());
    let focused = window.focused();
    let tiles = gallery::tiles();
    let on = tiles.iter().find(|t| Some(t.tile.node()) == focused);
    assert_eq!(on.map(|t| &t.shot), Some(&tile.shot));

    // A screenshot has nothing to play.
    window.focus(Some(tiles[0].tile.node()), Some(true));
    key(&window, VK_RETURN);
    settle(&lab.ui);
    assert!(gallery::player().unwrap().timeline().is_none());
    assert!(find(gallery::snapshot(), Role::Button, "Trim").is_none());
}

/// The pointer over `on` at a share of its width, as the window tells it.
fn point_at(window: &Window, on: &dyn Widget, share: f32) {
    let of = gallery::snapshot().unwrap().elements;
    let r = of.iter().find(|e| e.access.node == on.node()).unwrap().rect;
    let at = (r.x + r.w * share, r.y + r.h / 2.0);
    on.input(window, &Event::Hover(on.node(), true)).unwrap();
    on.input(window, &Event::Pointer(on.node(), at)).unwrap();
}

#[test]
fn the_pointer_goes_through_a_clip() {
    let _only = common::exclusive();
    let lab = Lab::new("through", |_| {});
    let window = lab.open_gallery();
    let tiles = gallery::tiles();
    let (picture, clip) = (&tiles[0], &tiles[1]);
    // Past it, nothing is read.
    point_at(&window, &clip.tile, 0.25);
    assert_eq!(clip.thumb.at(), None);
    wait(&lab.ui, 400);
    let at = clip.thumb.at().expect("the frame under it");
    assert!((at - 0.25).abs() < 0.05, "{at}");
    point_at(&window, &clip.tile, 0.75);
    let at = clip.thumb.at().unwrap();
    assert!((at - 0.75).abs() < 0.05, "{at}");
    let node = clip.tile.node();
    clip.tile
        .input(&window, &Event::Hover(node, false))
        .unwrap();
    assert_eq!(clip.thumb.at(), None, "its picture again");
    // A screenshot stays as it is.
    point_at(&window, &picture.tile, 0.5);
    wait(&lab.ui, 400);
    assert_eq!(picture.thumb.at(), None);

    // In the player, the timeline shows the frame under the pointer.
    window.focus(Some(node), Some(true));
    key(&window, VK_RETURN);
    settle(&lab.ui);
    let timeline = gallery::player().unwrap().timeline().unwrap().clone();
    assert!(!timeline.frame_shown());
    let position = timeline.nodes()[0];
    let over = |x: f32| Event::Pointer(position, (x, 0.0));
    timeline.input(&window, &over(400.0)).unwrap();
    assert!(timeline.frame_shown());
    timeline
        .input(&window, &Event::Hover(position, false))
        .unwrap();
    assert!(!timeline.frame_shown());
}

#[test]
fn a_file_that_cannot_be_read_says_so() {
    let _only = common::exclusive();
    let lab = Lab::new("refused", |_| {});
    capture_player::use_fake(Some(Rc::new(|_: &Path| Read::Nothing)));
    let window = lab.open_gallery();
    window.focus(Some(gallery::tiles()[1].tile.node()), Some(true));
    key(&window, VK_RETURN);
    settle(&lab.ui);
    let words = tr("VANTA can't show this file. Another app may.");
    assert!(says(gallery::snapshot(), words));
    assert!(find(gallery::snapshot(), Role::Button, "Open in another app").is_some());
}

/// The video at `from`, written again as the recorder writes one: the
/// gallery reads VANTA's own files only.
fn as_ours(from: &Path, to: &Path, size: (u32, u32)) {
    use vanta_capture::codec::Codec;
    use vanta_capture::mp4::Mp4Writer;
    use vanta_capture::stream::{Colour, VideoParams};
    use windows::Win32::Media::MediaFoundation::*;
    let kind = VideoParams {
        width: size.0,
        height: size.1,
        codec: Codec::H264,
        colour: Colour::Sdr,
    };
    let mut ours = Mp4Writer::new(std::fs::File::create(to).unwrap(), kind, &[]).unwrap();
    // SAFETY: a reader this test owns; every buffer is read while it is
    // locked.
    unsafe {
        MFStartup(MF_VERSION, MFSTARTUP_LITE).unwrap();
        let url = windows::core::HSTRING::from(from.as_os_str());
        let reader = MFCreateSourceReaderFromURL(&url, None).unwrap();
        let first = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // The pictures as they are, not decoded; what they are made with
        // stands in the file's index.
        let is = reader.GetNativeMediaType(first, 0).unwrap();
        reader.SetCurrentMediaType(first, None, &is).unwrap();
        let long = is.GetBlobSize(&MF_MT_MPEG_SEQUENCE_HEADER).unwrap();
        let mut heads = vec![0; long as usize];
        is.GetBlob(&MF_MT_MPEG_SEQUENCE_HEADER, &mut heads, None)
            .unwrap();
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            reader
                .ReadSample(
                    first,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
                .unwrap();
            if let Some(sample) = sample {
                let key = sample.GetUINT32(&MFSampleExtension_CleanPoint) == Ok(1);
                let buffer = sample.ConvertToContiguousBuffer().unwrap();
                let (mut at, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut at, None, Some(&mut len)).unwrap();
                let mut data = if key { heads.clone() } else { Vec::new() };
                data.extend_from_slice(std::slice::from_raw_parts(at, len as usize));
                buffer.Unlock().unwrap();
                ours.write_video(time, key, &data).unwrap();
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        drop(reader);
        let _ = MFShutdown();
    }
    ours.finish().unwrap();
}

#[test]
fn a_video_plays_and_its_file_is_let_go_of_at_once() {
    let _only = common::exclusive();
    let lab = Lab::new("plays", |_| {});
    let file = lab.dir.join("Ride 2026-12-24 21-30-05 Clip.mp4");
    let made = lab.dir.join("made.mp4");
    video::write_video(&made, (640, 360), 30, 90, false);
    as_ours(&made, &file, (640, 360));
    let mut one = shot("Ride 2026-12-24 21-30-05 Clip.mp4", What::Clip, 5, 1);
    one.path = file.clone();
    capture_shelf::use_fake(Some(vec![one]));
    capture_frames::use_fake(None);
    capture_player::use_fake(None);
    let window = lab.open_gallery();
    // Its first picture and its length are read from the file.
    let long = || described(gallery::snapshot(), "0:03");
    assert!(lab.ui.run_until(long, Duration::from_secs(10)).unwrap());
    window.focus(Some(gallery::tiles()[0].tile.node()), Some(true));
    key(&window, VK_RETURN);
    let plays = || {
        let player = gallery::player();
        player.is_some_and(|p| p.plays() && p.timeline().is_some_and(|t| t.at() > SECOND / 2))
    };
    assert!(
        lab.ui.run_until(plays, Duration::from_secs(15)).unwrap(),
        "it plays by itself"
    );
    // At its end it stands there, paused.
    let ended = || gallery::player().is_some_and(|p| !p.plays());
    assert!(lab.ui.run_until(ended, Duration::from_secs(10)).unwrap());
    let player = gallery::player().unwrap();
    let at = player.timeline().unwrap().at();
    assert!((2 * SECOND..=4 * SECOND).contains(&at), "{at}");
    drop(player);
    key(&window, VK_ESCAPE);
    settle(&lab.ui);
    // Nothing holds it: it may be deleted, or named anew.
    let to = lab.dir.join("moved.mp4");
    let until = Instant::now() + Duration::from_secs(5);
    let moved = loop {
        let r = std::fs::rename(&file, &to);
        if r.is_ok() || Instant::now() > until {
            break r;
        }
        wait(&lab.ui, 50);
    };
    moved.unwrap();
}

#[test]
fn the_panel_does_the_three_things_and_says_how_it_stands() {
    let _only = common::exclusive();
    let lab = Lab::new("panel", |_| {});
    let window = lab.open_panel();
    let mut affinity = 0;
    // SAFETY: a query of a window of this thread.
    unsafe { GetWindowDisplayAffinity(window.hwnd().unwrap(), &mut affinity).unwrap() };
    assert_eq!(affinity, WDA_EXCLUDEFROMCAPTURE.0, "in no video");
    let of = |name: &str| find(panel::snapshot(), Role::Button, name);
    for (name, keys) in [
        ("Save replay", "Alt+F10"),
        ("Record", "Alt+F9"),
        ("Screenshot", "Alt+F1"),
    ] {
        let a = of(name).unwrap_or_else(|| panic!("no {name}"));
        assert_eq!(a.description, keys, "{name}");
    }
    assert!(says(panel::snapshot(), "Instant replay is on"));
    let source = find(panel::snapshot(), Role::ComboBox, "What is captured").unwrap();
    assert_eq!(source.value.as_deref(), Some("Automatic"));
    assert!(says(panel::snapshot(), "free, room for about"));
    let meter = |name: &str| {
        let a = all(panel::snapshot());
        let a = a.into_iter().find(|a| a.name == name && a.range.is_some());
        a.unwrap().range.unwrap().value
    };
    assert!((meter("The PC's sound") - 0.62).abs() < 0.02);
    assert!((meter("Microphone") - 0.35).abs() < 0.02);
    assert_eq!(panel::tiles().len(), 4, "the last of them");
    assert_eq!(panel::tiles()[0].shot.what, What::Screenshot);

    // How well it is recorded is chosen here too.
    let quality = find(panel::snapshot(), Role::ComboBox, "Video quality").unwrap();
    assert_eq!(quality.value.as_deref(), Some("Balanced"));
    lab.press_panel(Role::ComboBox, "Video quality", VK_DOWN);
    assert_eq!(lab.stored().capture_preset, "quality");

    // Recording, the button ends it and the time runs.
    recorder_host::use_fake(Some(Status {
        state: State::Recording,
        since: Instant::now().checked_sub(Duration::from_secs(83)),
        ..Status::default()
    }));
    panel::recorder_changed();
    settle(&lab.ui);
    assert!(of("Record").is_none());
    assert_eq!(of("Stop").unwrap().checked, None);
    assert!(says(panel::snapshot(), "1:23"));

    key(&window, VK_ESCAPE);
    wait(&lab.ui, 50);
    assert!(!panel::is_open());
}

#[test]
fn with_the_replay_off_the_panel_says_so() {
    let _only = common::exclusive();
    let lab = Lab::new("off", |s| s.capture_replay = false);
    recorder_host::use_fake(Some(Status::default()));
    recorder_host::use_fake_levels(None);
    capture_shelf::use_fake(Some(Vec::new()));
    lab.open_panel();
    let save = find(panel::snapshot(), Role::Button, "Save replay").unwrap();
    assert_eq!(save.description, "Off");
    // Turned on elsewhere meanwhile, and off again.
    for (on, under) in [(true, "Alt+F10"), (false, "Off")] {
        let mut s = lab.stored();
        s.capture_replay = on;
        vanta_core::settings::persist_settings(&lab.dir, &s).unwrap();
        panel::settings_changed(&s);
        settle(&lab.ui);
        let save = find(panel::snapshot(), Role::Button, "Save replay").unwrap();
        assert_eq!(save.description, under);
    }
    assert!(says(panel::snapshot(), "Not recording"));
    assert!(says(
        panel::snapshot(),
        "They move while something is recorded."
    ));
    // Once something is, the line goes, and it comes back after it.
    for (state, quiet) in [(State::Recording, false), (State::Waiting, true)] {
        recorder_host::use_fake(Some(Status {
            state,
            ..Status::default()
        }));
        panel::recorder_changed();
        settle(&lab.ui);
        let line = "They move while something is recorded.";
        assert_eq!(says(panel::snapshot(), line), quiet, "{state:?}");
    }
    assert!(says(panel::snapshot(), "What you capture shows here."));
    // To the gallery: the panel goes.
    lab.press_panel(Role::Button, "Open the gallery", VK_RETURN);
    assert!(!panel::is_open());
    assert!(gallery::is_open());
}

/// The gallery, the player, the trim and the panel, for the design gate:
/// `VANTA_SHOTS=<folder> cargo test -p vanta --test capture_gallery
/// gallery_shots -- --ignored`. The panel stands over a made-up game.
#[test]
#[ignore = "writes pictures; run by hand"]
fn gallery_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let lab = Lab::new("shots", |_| {});
    SHARP.set(true);
    let shoot = |window: &Window, name: &str| {
        wait(&lab.ui, 300);
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
    };
    for (language, theme, look) in [
        ("en", Theme::Dark, "en-dark"),
        ("ar", Theme::Light, "ar-light"),
        ("ar", Theme::Dark, "ar-dark"),
        ("en", Theme::Light, "en-light"),
    ] {
        set_language(language);
        gallery::picture_in(Some(theme));
        panel::picture_in(Some(theme));
        let window = lab.open_gallery();
        shoot(&window, &format!("gallery-{look}"));
        window.focus(Some(gallery::tiles()[1].tile.node()), Some(false));
        key(&window, VK_RETURN);
        settle(&lab.ui);
        let player = gallery::player().unwrap();
        let timeline = player.timeline().unwrap().clone();
        window.focus(Some(timeline.nodes()[0]), Some(false));
        for _ in 0..17 {
            key(&window, VK_RIGHT);
        }
        window.focus(None, Some(false));
        shoot(&window, &format!("player-{look}"));
        player.trim(true);
        settle(&lab.ui);
        // From the first mark's second to the last's.
        window.focus(Some(timeline.nodes()[1]), Some(false));
        for _ in 0..10 {
            key(&window, VK_RIGHT);
        }
        window.focus(Some(timeline.nodes()[2]), Some(false));
        for _ in 0..9 {
            key(&window, VK_LEFT);
        }
        window.focus(None, Some(false));
        settle(&lab.ui);
        shoot(&window, &format!("trim-{look}"));
        gallery::close();
        wait(&lab.ui, 100);
        let game = game_behind(&lab.ui);
        let window = lab.open_panel();
        // SAFETY: a window of this thread; the picture is of it alone.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_NONE};
            SetWindowDisplayAffinity(window.hwnd().unwrap(), WDA_NONE).unwrap();
        }
        shoot(&window, &format!("panel-{look}"));
        panel::close();
        game.close();
        wait(&lab.ui, 100);
    }
}

/// What stands there at other times: nothing yet, a recording, a pointer
/// over a clip and over the timeline, a menu, a file that cannot be read.
#[test]
#[ignore = "writes pictures; run by hand"]
fn state_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    let lab = Lab::new("states", |_| {});
    SHARP.set(true);
    let shoot = |window: &Window, name: &str| {
        wait(&lab.ui, 300);
        let image = common::capture(window.hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{name}.bmp"), image.bmp()).unwrap();
    };
    let seen = |window: &Window| {
        // SAFETY: a window of this thread; the picture is of it alone.
        unsafe {
            use windows::Win32::UI::WindowsAndMessaging::{SetWindowDisplayAffinity, WDA_NONE};
            SetWindowDisplayAffinity(window.hwnd().unwrap(), WDA_NONE).unwrap();
        }
    };
    for (language, theme, look) in [
        ("en", Theme::Dark, "en-dark"),
        ("ar", Theme::Light, "ar-light"),
    ] {
        set_language(language);
        gallery::picture_in(Some(theme));
        panel::picture_in(Some(theme));
        let window = lab.open_gallery();
        point_at(&window, &gallery::tiles()[1].tile, 0.6);
        shoot(&window, &format!("through-{look}"));
        window.focus(Some(gallery::tiles()[1].tile.node()), Some(true));
        key(&window, VK_RETURN);
        settle(&lab.ui);
        let timeline = gallery::player().unwrap().timeline().unwrap().clone();
        let over = Event::Pointer(timeline.nodes()[0], (700.0, 0.0));
        timeline.input(&window, &over).unwrap();
        shoot(&window, &format!("timeline-{look}"));
        key(&window, VK_ESCAPE);
        settle(&lab.ui);
        window.focus(Some(gallery::tiles()[0].tile.node()), Some(false));
        key(&window, VK_RETURN);
        settle(&lab.ui);
        shoot(&window, &format!("screenshot-{look}"));
        gallery::close();
        capture_shelf::use_fake(Some(Vec::new()));
        let window = lab.open_gallery();
        shoot(&window, &format!("empty-{look}"));
        gallery::close();
        recorder_host::use_fake(Some(Status::default()));
        recorder_host::use_fake_levels(None);
        let window = lab.open_panel();
        seen(&window);
        shoot(&window, &format!("panel-off-{look}"));
        panel::close();
        capture_shelf::use_fake(Some(shots()));
        recorder_host::use_fake(Some(Status {
            state: State::Recording,
            since: Instant::now().checked_sub(Duration::from_secs(83)),
            ..Status::default()
        }));
        recorder_host::use_fake_levels(Some([0.62, 0.35]));
        let window = lab.open_panel();
        seen(&window);
        shoot(&window, &format!("panel-records-{look}"));
        panel::close();
        recorder_host::use_fake(Some(Status {
            state: State::Keeping,
            ..Status::default()
        }));
        wait(&lab.ui, 100);
    }
}

/// A made-up game under the panel, where the panel is: off the screen.
fn game_behind(ui: &Rc<Ui>) -> Window {
    use windows::core::Interface;
    let (r, _) = common::offscreen_work();
    let window = Window::overlay(ui, r, Theme::Dark, 1.0).unwrap();
    let sprite = ui.compositor().CreateSpriteVisual().unwrap();
    let size = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    sprite
        .SetSize(windows_numerics::Vector2 {
            X: size.0,
            Y: size.1,
        })
        .unwrap();
    let c = ui.compositor();
    let brush = c.CreateLinearGradientBrush().unwrap();
    for (at, colour) in [(0.0, 0xFF3A_4A6B), (0.6, 0xFFB5_7A55), (1.0, 0xFF1D_2030)] {
        let [a, r, g, b] = u32::to_be_bytes(colour);
        let colour = windows::UI::Color {
            A: a,
            R: r,
            G: g,
            B: b,
        };
        let stop = c.CreateColorGradientStopWithOffsetAndColor(at, colour);
        brush.ColorStops().unwrap().Append(&stop.unwrap()).unwrap();
    }
    sprite.SetBrush(&brush).unwrap();
    let children = window.root().Children().unwrap();
    children
        .InsertAtBottom(&sprite.cast::<windows::UI::Composition::Visual>().unwrap())
        .unwrap();
    window.show(true);
    wait(ui, 200);
    window
}

/// The favourite chip in the player tells whether it is one.
#[test]
fn a_favourite_is_told_in_the_player() {
    let _only = common::exclusive();
    let lab = Lab::new("star", |_| {});
    let window = lab.open_gallery();
    let tiles = gallery::tiles();
    let one = tiles.iter().find(|t| t.shot.favourite).unwrap();
    window.focus(Some(one.tile.node()), Some(true));
    key(&window, VK_RETURN);
    settle(&lab.ui);
    let star = || find(gallery::snapshot(), Role::ToggleButton, "Favourite").unwrap();
    assert_eq!(star().checked, Some(Checked::On));

    // The list cannot be written: it is one still.
    let list = lab.dir.join(capture_files::LIST);
    let _ = std::fs::remove_file(&list);
    std::fs::create_dir(&list).unwrap();
    lab.press(Role::ToggleButton, "Favourite", VK_SPACE);
    wait(&lab.ui, 100);
    assert_eq!(star().checked, Some(Checked::On));
    // Now it can.
    std::fs::remove_dir(&list).unwrap();
    lab.press(Role::ToggleButton, "Favourite", VK_SPACE);
    wait(&lab.ui, 100);
    assert_eq!(star().checked, Some(Checked::Off));
}

/// A video of one picture has no length: moving a handle of its part ended
/// the program.
#[test]
fn a_video_without_a_length_is_trimmed_without_harm() {
    let _only = common::exclusive();
    let lab = Lab::new("still", |_| {});
    capture_player::use_fake(Some(Rc::new(|_: &Path| Read::Video {
        long: 0,
        marks: Vec::new(),
    })));
    let window = lab.open_gallery();
    window.focus(Some(gallery::tiles()[1].tile.node()), Some(true));
    key(&window, VK_RETURN);
    settle(&lab.ui);
    lab.press(Role::Button, "Trim", VK_RETURN);
    let player = gallery::player().unwrap();
    let timeline = player.timeline().unwrap().clone();
    for (handle, vk) in [(1, VK_RIGHT), (1, VK_HOME), (2, VK_LEFT), (2, VK_END)] {
        window.focus(Some(timeline.nodes()[handle]), Some(true));
        key(&window, vk);
        assert_eq!(timeline.part(), Some((0, 1)));
    }
}
