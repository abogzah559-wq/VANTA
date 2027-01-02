//! The Capture page (`05` C2, C3), in the app itself: a data folder of the
//! test's own, the settings window off the screen, and a PC and apps made up
//! by the test ([`vanta::home::capture_video::use_fake`],
//! [`vanta::home::capture_apps::use_fake`]): neither the recorder nor
//! Windows' mixer is asked and nothing is recorded.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use vanta::home::capture_files::{Drive, There};
use vanta::home::capture_replay::Room;
use vanta::home::capture_sound::Mic;
use vanta::home::capture_sources::{Screen, There as Shown};
use vanta::home::capture_video::{self, Pc};
use vanta::home::{capture_apps, capture_control, capture_files, capture_page};
use vanta::home::{
    capture_inside, capture_over, capture_quiet, capture_replay, capture_signs, capture_sound,
    capture_sources,
    capture_test::{self, Test},
    pages,
};
use vanta::i18n::{tr, trf, trn};
use vanta::recorder::State;
use vanta::recorder_host::{self, NoTest, Status};
use vanta::report;
use vanta_capture::check::Checked;
use vanta_capture::codec::{Able, Codec};
use vanta_capture::listen::Listen;
use vanta_capture::names::What;
use vanta_capture::over::{Corner, Large, Webcam};
use vanta_capture::protocol::{Running, Tested};
use vanta_capture::shelf::Shelf;
use vanta_core::settings::Settings;
use vanta_ui::widgets::{Access, Role};
use windows::Win32::Foundation::RECT;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowDisplayAffinity, GetWindowRect, SetWindowDisplayAffinity, SetWindowPos,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
};

use page_lab::*;

const VK_F4: u16 = 0x73;

fn pc(has: &[&str], size: (u32, u32), refresh: u32, bright: bool) -> Pc {
    Pc {
        has: has.iter().map(|w| Able::parse(w).unwrap()).collect(),
        size,
        part: false,
        refresh,
        bright,
    }
}

/// A PC with a new graphics card and a large fast screen.
fn new_pc(bright: bool) -> Pc {
    pc(&["h264", "hevc:10", "av1:10"], (3840, 2160), 144, bright)
}

/// Where the videos go, with so many GB free.
fn drive(gb: u64) -> Drive {
    Drive {
        videos: r"D:\Videos".into(),
        is: There::Free(gb << 30),
    }
}

/// So many screens beside each other, and two windows.
fn shown(screens: i32) -> Shown {
    let screen = |i: i32| Screen {
        name: format!(r"\\.\DISPLAY{}", i + 1),
        number: i as u32 + 1,
        line: format!("{}. Studio, 2560 × 1440", i + 1),
    };
    Shown {
        screens: (0..screens).map(screen).collect(),
        windows: vec![(0x51, "Ride".into()), (0x52, "Letters".into())],
    }
}

/// Three apps with sound.
const APPS: [(&str, &str); 3] = [
    (r"C:\Chat\app-2\Chat.exe", "Chat"),
    (r"C:\Games\Ride\ride.exe", "Ride"),
    (r"C:\Music\tunes.exe", "Tunes"),
];

/// The app with the Capture page open on `pc`, with a microphone.
fn open(what: &str, pc: Pc, change: impl FnOnce(&mut Settings)) -> Lab {
    open_with(what, pc, Mic::There("Headset Microphone".into()), change)
}

fn open_with(what: &str, pc: Pc, mic: Mic, change: impl FnOnce(&mut Settings)) -> Lab {
    capture_video::use_fake(Some(pc));
    capture_apps::use_fake(Some(&APPS));
    capture_sound::use_fake_mic(Some(mic));
    capture_files::use_fake(Some(drive(212)));
    capture_replay::use_fake(Some(Room {
        memory: 16 << 30,
        drives: vec!['C', 'D'],
    }));
    recorder_host::use_fake(Some(Status::default()));
    capture_sources::use_fake(Some(shown(2)));
    capture_quiet::use_fake(Some(Rc::default()));
    let lab = Lab::new(what, pages::capture(), capture_page::content(), change);
    wait(&lab.ui, 300);
    lab
}

/// What the row whose control is `name` says under its name.
fn caption(lab: &Lab, name: &str) -> String {
    let rows = lab.all(Role::Text);
    let row = rows.into_iter().find(|a| a.name == tr(name));
    let row = row.unwrap_or_else(|| panic!("no row named {name}"));
    row.description
}

/// What the row of the switch `name` says under its name.
fn said(lab: &Lab, name: &str) -> String {
    lab.get(Role::Switch, name).description
}

/// Whether the page says this somewhere, a warning for one.
fn is_there(lab: &Lab, words: &str) -> bool {
    wait(&lab.ui, 100);
    let all = lab.elements();
    all.iter().any(|(a, _)| a.name.contains(words))
}

fn chosen(lab: &Lab, role: Role) -> Vec<String> {
    let on = |a: &Access| a.selected == Some(true);
    let all = lab.all(role).into_iter().filter(on);
    all.map(|a| a.name).collect()
}

fn value(lab: &Lab, role: Role, name: &str) -> String {
    lab.get(role, tr(name)).value.unwrap_or_default()
}

#[test]
fn a_preset_is_chosen_and_an_option_makes_it_ones_own() {
    let _only = common::exclusive();
    let lab = open("presets", new_pc(false), |_| {});
    assert_eq!(chosen(&lab, Role::Button), ["Balanced"]);
    assert_eq!(value(&lab, Role::ComboBox, "Codec"), "H.264");
    assert_eq!(
        chosen(&lab, Role::RadioButton),
        [
            trf("{}p", &[&1440]).as_str(),
            "60",
            "Good",
            "Separate",
            "MP4",
            "Game first",
            "PNG"
        ]
    );

    lab.press(Role::Button, "Quality", VK_RETURN);
    let s = lab.stored();
    assert_eq!(s.capture_preset, "quality");
    // What Custom was is left alone.
    assert_eq!((s.capture_codec.as_str(), s.capture_cq), ("h264", 24));
    assert_eq!(chosen(&lab, Role::Button), ["Quality"]);
    assert_eq!(value(&lab, Role::ComboBox, "Codec"), "HEVC");
    assert_eq!(
        chosen(&lab, Role::RadioButton),
        [
            "Native",
            "60",
            "High",
            "Separate",
            "MP4",
            "Game first",
            "PNG"
        ]
    );
    assert_eq!(value(&lab, Role::Slider, "Quality number"), "CQ 19");

    // From there, one option.
    lab.press(Role::RadioButton, "High", VK_RIGHT);
    let s = lab.stored();
    assert_eq!(s.capture_preset, "custom");
    assert_eq!((s.capture_codec.as_str(), s.capture_cq), ("hevc", 12));
    assert_eq!(s.capture_max_height, 0);
    assert_eq!(chosen(&lab, Role::Button), ["Custom"]);
    // A preset, and back to one's own.
    lab.press(Role::Button, "Performance", VK_RETURN);
    assert_eq!(value(&lab, Role::Slider, "Quality number"), "CQ 28");
    lab.press(Role::Button, "Custom", VK_RETURN);
    assert_eq!(value(&lab, Role::Slider, "Quality number"), "CQ 12");
    assert_eq!(value(&lab, Role::ComboBox, "Codec"), "HEVC");

    // The slider goes up to the best.
    lab.press(Role::Slider, "Quality number", VK_LEFT);
    wait(&lab.ui, 600);
    assert_eq!(lab.stored().capture_cq, 13);
    lab.press(Role::Slider, "Quality number", VK_END);
    wait(&lab.ui, 600);
    assert_eq!(lab.stored().capture_cq, 1);
    lab.press(Role::ComboBox, "Codec", VK_DOWN);
    assert_eq!(lab.stored().capture_codec, "av1");
}

#[test]
fn a_bitrate_takes_the_place_of_the_quality() {
    let _only = common::exclusive();
    let lab = open("rate", new_pc(false), |s| {
        s.capture_preset = "custom".into();
        s.capture_cq = 15;
    });
    assert!(lab.find(Role::Slider, "Bitrate").is_none());
    lab.press(Role::ComboBox, "Rate control", VK_DOWN);
    assert_eq!(lab.stored().capture_rate, "cbr");
    assert!(lab.find(Role::Slider, "Quality number").is_none());
    assert!(lab.find(Role::RadioButton, "Highest").is_none());
    assert_eq!(value(&lab, Role::Slider, "Bitrate"), "20 Mb/s");
    lab.press(Role::Slider, "Bitrate", VK_RIGHT);
    wait(&lab.ui, 600);
    let s = lab.stored();
    assert_eq!((s.capture_rate.as_str(), s.capture_bitrate), ("cbr", 25));
    lab.press(Role::ComboBox, "Rate control", VK_DOWN);
    let s = lab.stored();
    assert_eq!((s.capture_rate.as_str(), s.capture_bitrate), ("vbr", 25));
    // Back: the quality there was.
    lab.press(Role::ComboBox, "Rate control", VK_HOME);
    assert_eq!(lab.stored().capture_rate, "cq");
    assert_eq!(value(&lab, Role::Slider, "Quality number"), "CQ 15");

    lab.press(Role::SpinButton, "Key frame interval", VK_UP);
    wait(&lab.ui, 300);
    assert_eq!(lab.stored().capture_key_seconds, 3);
}

#[test]
fn hdr_leaves_the_preset_and_says_what_it_needs() {
    let _only = common::exclusive();
    let lab = open("hdr", new_pc(true), |_| {});
    assert!(!lab.is_on("Record in HDR"));
    lab.press(Role::Switch, "Record in HDR", VK_SPACE);
    let s = lab.stored();
    assert!(s.capture_hdr);
    assert_eq!(s.capture_preset, "balanced");
    let hdr = lab.get(Role::Switch, "Record in HDR");
    assert!(hdr.description.contains("HEVC"));
    // H.264 stays chosen; the page says that the videos are in another.
    assert_eq!(value(&lab, Role::ComboBox, "Codec"), "H.264");
    drop(lab);

    // Ten bits is what it needs.
    let old = pc(&["h264", "hevc"], (1920, 1080), 60, true);
    let lab = open("no-hdr", old, |s| s.capture_hdr = true);
    let hdr = lab.get(Role::Switch, "Record in HDR");
    assert!(!hdr.enabled && !lab.is_on("Record in HDR"));
    assert!(lab.stored().capture_hdr, "kept for another card");
}

#[test]
fn without_an_encoder_the_page_says_what_the_processor_does() {
    let _only = common::exclusive();
    let lab = open("software", pc(&[], (2560, 1440), 60, false), |s| {
        s.capture_preset = "quality".into();
    });
    let said = trf(
        "This PC's graphics card can't make videos, so the processor does: {}p at {} frames a second at most.",
        &[&1080, &30],
    );
    assert!(lab.elements().iter().any(|(a, _)| a.name == said));
    assert_eq!(value(&lab, Role::ComboBox, "Codec"), "H.264");
    assert!(!lab.get(Role::ComboBox, "Codec").enabled);
    assert_eq!(
        chosen(&lab, Role::RadioButton),
        [
            "1080p",
            "30",
            "High",
            "Separate",
            "MP4",
            "Game first",
            "PNG"
        ]
    );
    let offered: Vec<String> = lab
        .all(Role::RadioButton)
        .into_iter()
        .filter(|a| a.enabled)
        .map(|a| a.name)
        .collect();
    let all = [
        "1080p",
        "720p",
        "30",
        "Low",
        "Good",
        "High",
        "Highest",
        "Separate",
        "Together",
        "MP4",
        "MKV",
        "Game first",
        "Date first",
        "PNG",
        "JPEG",
        "WebP",
    ];
    assert_eq!(offered, all);
}

#[test]
fn a_minute_is_told_for_each_preset_and_follows_the_options() {
    let _only = common::exclusive();
    let lab = open("minute", new_pc(false), |_| {});
    let told = |name: &str| lab.get(Role::Button, name).description;
    assert!(told("Performance").contains("1080p, 60 FPS, H.264"));
    assert!(told("Quality").contains("2160p, 60 FPS, HEVC"));
    let before = caption(&lab, "Quality number");
    lab.press(Role::RadioButton, "Good", VK_LEFT);
    let after = caption(&lab, "Quality number");
    assert_ne!(before, after);
    assert!(caption(&lab, "A minute of a game").contains("2560 × 1440"));
}

#[test]
fn apps_are_left_out_one_by_one() {
    let _only = common::exclusive();
    let lab = open("left-out", new_pc(false), |s| {
        // Its folder was another then; and one with no sound now.
        s.capture_left_out = vec![r"C:\Chat\app-1\chat.exe".into(), r"D:\Old\radio.exe".into()];
    });
    let what = "Apps in the recording";
    assert_eq!(value(&lab, Role::ComboBox, what), "All apps");
    assert!(lab.find(Role::Switch, "Chat").is_none());
    assert!(lab.find(Role::Button, "Choose…, Another app").is_none());

    lab.press(Role::ComboBox, what, VK_END);
    wait(&lab.ui, 300);
    assert_eq!(lab.stored().capture_listen, "but");
    assert!(!lab.is_on("Chat") && lab.is_on("Ride") && lab.is_on("Tunes"));
    assert_eq!(said(&lab, "Chat"), "Left out");
    assert_eq!(said(&lab, "Ride"), "Recorded");
    // By its file: it is not running.
    assert!(!lab.is_on("radio"));

    lab.press(Role::Switch, "Tunes", VK_SPACE);
    lab.press(Role::Switch, "Chat", VK_SPACE);
    let s = lab.stored();
    assert_eq!(
        s.capture_left_out,
        [r"D:\Old\radio.exe", r"C:\Music\tunes.exe"]
    );
    let asked = Listen::But(vec!["radio.exe".into(), "tunes.exe".into()]);
    assert_eq!(capture_sound::listen(&s), Some(asked));
    assert_eq!(said(&lab, "Tunes"), "Left out");

    // One chosen by its program.
    capture_sound::add_app(r"E:\Talk\talk.exe");
    wait(&lab.ui, 300);
    assert!(!lab.is_on("talk"));
    assert!(lab.find(Role::Button, "Choose…, Another app").is_some());

    // The game alone: no apps to choose from.
    lab.press(Role::ComboBox, what, VK_UP);
    wait(&lab.ui, 300);
    assert_eq!(lab.stored().capture_listen, "game");
    assert!(lab.find(Role::Switch, "Chat").is_none());
}

/// The page is made again with the apps in it: whoever chose stays where
/// they were.
#[test]
fn choosing_what_is_heard_keeps_the_place_and_says_when_no_app_plays() {
    let _only = common::exclusive();
    let lab = open("place", new_pc(false), |_| {});
    capture_apps::use_fake(Some(&[]));
    // The first one is chosen already: the page only goes there.
    let what = "Apps in the recording";
    lab.press(Role::ComboBox, what, VK_HOME);
    wait(&lab.ui, 300);
    let before = lab.scroll().state().offset;
    assert!(before.1 > 0.0);
    lab.press(Role::ComboBox, what, VK_END);
    wait(&lab.ui, 300);
    let on = lab
        .s
        .window()
        .focused()
        .expect("something has the keyboard");
    let on = lab.elements().into_iter().find(|(a, _)| a.node == on);
    let (on, _) = on.expect("it is on the page");
    assert_eq!(
        (on.name.as_str(), on.value.as_deref()),
        (what, Some("All but some"))
    );
    assert_eq!(lab.scroll().state().offset, before);
    assert_eq!(
        caption(&lab, what),
        "No app plays now. Start one and it is here, or choose it."
    );
}

#[test]
fn each_sound_has_its_volume_and_two_have_tracks() {
    let _only = common::exclusive();
    let lab = open("sound", new_pc(false), |_| {});
    let (pc, voice) = ("The PC's volume", "Your voice's volume");
    lab.press(Role::Slider, pc, VK_LEFT);
    lab.press(Role::Slider, voice, VK_RIGHT);
    wait(&lab.ui, 600);
    let s = lab.stored();
    assert_eq!((s.capture_volume, s.capture_mic_volume), (0.95, 1.05));
    assert_eq!(value(&lab, Role::Slider, pc), "95%");
    assert!(caption(&lab, pc).starts_with("95%") && caption(&lab, voice).starts_with("105%"));
    assert_eq!(
        said(&lab, "Microphone"),
        "Your voice, from Headset Microphone."
    );

    assert_eq!(capture_sound::tracks(&s), 3);
    lab.press(Role::RadioButton, "Separate", VK_RIGHT);
    let s = lab.stored();
    assert!(!s.capture_apart);
    assert_eq!(capture_sound::tracks(&s), 1);

    // One sound alone is one track, and has no more to say.
    lab.press(Role::Switch, "Microphone", VK_SPACE);
    assert!(!lab.stored().capture_mic);
    assert!(lab.find(Role::Slider, voice).is_none());
    assert!(lab.find(Role::RadioButton, "Separate").is_none());
    let pc_says = || said(&lab, "The PC's sound");
    assert_eq!(pc_says(), "What the PC plays is in your videos.");
    lab.press(Role::Switch, "The PC's sound", VK_SPACE);
    assert_eq!(
        pc_says(),
        "Off, as the microphone is: your videos are silent."
    );
    lab.press(Role::Switch, "Microphone", VK_SPACE);
    assert_eq!(pc_says(), "Off: your videos have your voice alone.");
    lab.press(Role::Switch, "Microphone", VK_SPACE);
    let s = lab.stored();
    assert_eq!(
        (capture_sound::listen(&s), capture_sound::tracks(&s)),
        (None, 0)
    );
    assert!(lab.find(Role::Slider, pc).is_none());
    assert!(lab.find(Role::ComboBox, "Apps in the recording").is_none());
}

#[test]
fn files_are_named_and_put_as_one_likes() {
    let _only = common::exclusive();
    let lab = open("files", new_pc(false), |_| {});
    let folder = || caption(&lab, "Folder").replace(['\u{200E}', '\u{202A}', '\u{202C}'], "");
    assert_eq!(folder(), r"D:\Videos\VANTA, with 212 GB free.");
    // Nothing was saved yet: the nearest folder that is there is opened.
    let clips = lab.dir.join("Clips");
    let (told, shown) = std::sync::mpsc::channel();
    report::use_shower(Some(std::sync::Arc::new(move |p: &std::path::Path| {
        let _ = told.send(p.to_path_buf());
    })));
    capture_files::set_folder(&clips);
    lab.press(Role::Button, "Open, Folder", VK_SPACE);
    assert_eq!(shown.try_recv().ok().as_ref(), Some(&lab.dir));
    std::fs::create_dir(&clips).unwrap();
    lab.press(Role::Button, "Open, Folder", VK_SPACE);
    assert_eq!(shown.try_recv().ok(), Some(clips));
    report::use_shower(None);
    // Held together in lines of either direction.
    let example = |name: &str| format!("For example: \u{200E}{name}\u{200E}");
    let name = || caption(&lab, "File names");
    assert_eq!(name(), example("Game 2026-12-24 21-30-05 Clip.mp4"));
    lab.press(Role::RadioButton, "MP4", VK_RIGHT);
    assert_eq!(lab.stored().capture_container, "mkv");
    lab.press(Role::RadioButton, "Game first", VK_RIGHT);
    lab.press(Role::Switch, "Add the type to the name", VK_SPACE);
    let s = lab.stored();
    assert_eq!(
        (s.capture_names.as_str(), s.capture_names_kind),
        ("date", false)
    );
    assert_eq!(name(), example("2026-12-24 21-30-05 Game.mkv"));
    let folders = "A folder for each game";
    let one = said(&lab, folders);
    lab.press(Role::Switch, folders, VK_SPACE);
    assert!(!lab.stored().capture_folders);
    assert_ne!(said(&lab, folders), one);

    // Another folder, on a drive that is nearly full.
    capture_files::use_fake(Some(drive(1)));
    capture_files::set_folder(std::path::Path::new(r"E:\Clips"));
    assert_eq!(lab.stored().capture_folder, r"E:\Clips");
    assert_eq!(folder(), r"E:\Clips, with 1.00 GB free.");
    let warns = || is_there(&lab, "Too little to record to: 2 GB are always left free.");
    assert!(warns());
    capture_files::use_fake(Some(drive(212)));
    capture_files::set_folder(std::path::Path::new(r"F:\Clips"));
    assert!(!warns());
}

/// The drive the folder is on was pulled out: nothing can be saved, and
/// there is nothing to open.
#[test]
fn a_folder_whose_drive_is_gone_is_told() {
    let _only = common::exclusive();
    let lab = open("gone", new_pc(false), |s| s.capture_replay = true);
    let gone = "Its drive isn't connected. Nothing can be saved until it is";
    assert!(!is_there(&lab, gone) && lab.get(Role::Button, "Open, Folder").enabled);
    capture_files::use_fake(Some(Drive {
        is: There::Gone,
        ..drive(0)
    }));
    capture_files::set_folder(std::path::Path::new(r"E:\Clips"));
    capture_replay::set_folder(std::path::Path::new(r"E:\Buffer"));
    assert!(is_there(&lab, gone));
    assert!(!lab.get(Role::Button, "Open, Folder").enabled);
    let replay = "Its drive isn't connected: the replay is kept in memory.";
    assert!(is_there(&lab, replay));
}

#[test]
fn the_replay_says_what_it_takes_before_it_takes_it() {
    let _only = common::exclusive();
    let lab = open("replay", new_pc(false), |_| {});
    let about = || said(&lab, "Instant replay");
    let off = "Keeps the last moments, so that you can save what just happened.";
    assert_eq!(about(), off);
    // Off: nothing to set.
    for name in ["Length", "When it runs"] {
        assert!(lab.find(Role::ComboBox, name).is_none());
    }
    assert!(lab.find(Role::Slider, "Memory for it").is_none());

    lab.press(Role::Switch, "Instant replay", VK_SPACE);
    assert!(lab.stored().capture_replay);
    let first = trn("{} minutes", 3, &[&3]);
    assert_eq!(value(&lab, Role::ComboBox, "Length"), first);
    assert_eq!(value(&lab, Role::ComboBox, "When it runs"), "In games");
    let length = || caption(&lab, "Length");
    assert!(length().starts_with("Up to ") && length().ends_with(" of memory."));
    // Half an hour is more than the memory it is given, and no folder on a
    // drive was chosen.
    lab.press(Role::ComboBox, "Length", VK_END);
    assert_eq!(lab.stored().capture_seconds, 1800);
    assert!(length().starts_with("Only the last "), "{}", length());
    let none = "None is chosen yet: the replay is kept in memory, as far as it fits.";
    assert!(is_there(&lab, none));
    capture_replay::set_folder(std::path::Path::new(r"D:\Buffer"));
    assert!(!is_there(&lab, none));
    assert!(length().ends_with(" on the drive."), "{}", length());
    let place =
        caption(&lab, "Folder on a drive").replace(['\u{200E}', '\u{202A}', '\u{202C}'], "");
    assert_eq!(place, r"D:\Buffer\VANTA replay, with 212 GB free.");

    // In memory, whatever it comes to: a quarter of the PC's at the most.
    lab.press(Role::RadioButton, "Automatic", VK_RIGHT);
    assert_eq!(lab.stored().capture_keep, "memory");
    assert!(lab
        .find(Role::Button, "Choose…, Folder on a drive")
        .is_none());
    let short = length();
    lab.press(Role::Slider, "Memory for it", VK_HOME);
    wait(&lab.ui, 600);
    assert_eq!(lab.stored().capture_memory_mb, 128);
    assert_eq!(
        caption(&lab, "Memory for it"),
        "128 MB at the most, of the 4.00 GB this PC may give."
    );
    assert_ne!(length(), short);
    lab.press(Role::RadioButton, "Memory", VK_RIGHT);
    assert_eq!(lab.stored().capture_keep, "drive");
    assert!(lab.find(Role::Slider, "Memory for it").is_none());

    // What the recorder does, as it says so.
    let is = |state| {
        recorder_host::use_fake(Some(Status {
            state,
            ..Status::default()
        }));
        capture_page::shown_again();
        wait(&lab.ui, 100);
        about()
    };
    assert_eq!(is(State::Waiting), "Waits for a game.");
    assert_eq!(is(State::Keeping), "Alt+F10 saves the last 30 minutes.");
    assert!(is(State::Paused).starts_with("Paused until you are back."));
    let failed = "The recorder doesn't start. Turn this off and on to try again.";
    assert_eq!(is(State::Failed), format!("{off} {failed}"));
}

#[test]
fn the_replay_runs_for_the_apps_one_turns_on() {
    let _only = common::exclusive();
    let lab = open("replay-apps", new_pc(false), |s| s.capture_replay = true);
    let when = "When it runs";
    assert!(lab.find(Role::Switch, "Ride").is_none());
    lab.press(Role::ComboBox, when, VK_DOWN);
    wait(&lab.ui, 300);
    assert_eq!(lab.stored().capture_when, "apps");
    assert_eq!(said(&lab, "Ride"), "No replay for it");
    lab.press(Role::Switch, "Ride", VK_SPACE);
    assert_eq!(lab.stored().capture_apps, [APPS[1].0]);
    assert_eq!(said(&lab, "Ride"), "The replay runs for it");
    // One that is not open.
    capture_replay::add_app(r"E:\Draw\draw.exe");
    wait(&lab.ui, 300);
    assert!(lab.is_on("draw") && lab.is_on("Ride") && !lab.is_on("Chat"));
    let choose = "Choose…, Another app for the replay";
    assert!(lab.find(Role::Button, choose).is_some());

    lab.press(Role::ComboBox, when, VK_END);
    wait(&lab.ui, 300);
    let s = lab.stored();
    assert_eq!(
        (s.capture_when.as_str(), s.capture_apps.len()),
        ("always", 2)
    );
    assert!(lab.find(Role::Switch, "Ride").is_none());
}

#[test]
fn a_screenshot_is_what_one_chooses() {
    let _only = common::exclusive();
    let lab = open("shots", new_pc(false), |_| {});
    let about = || caption(&lab, "Screenshot files");
    assert_eq!(about(), "Exact, and every program opens it.");
    lab.press(Role::RadioButton, "PNG", VK_RIGHT);
    assert_eq!(lab.stored().capture_shot_kind, "jpg");
    assert!(about().starts_with("Small, for sending"), "{}", about());
    lab.press(Role::RadioButton, "JPEG", VK_RIGHT);
    assert_eq!(lab.stored().capture_shot_kind, "webp");
    for name in ["Copy screenshots", "Mouse pointer", "Capture notices"] {
        assert!(lab.is_on(name), "{name}");
        lab.press(Role::Switch, name, VK_SPACE);
    }
    let hdr = "Keep the light of HDR screens";
    assert!(!lab.is_on(hdr));
    lab.press(Role::Switch, hdr, VK_SPACE);
    let s = lab.stored();
    assert!(s.capture_shot_hdr && !s.capture_shot_copy);
    assert!(!s.capture_cursor && !s.capture_notices);
}

#[test]
fn what_is_captured_is_a_screen_a_part_of_one_or_a_window() {
    let _only = common::exclusive();
    let lab = open("sources", new_pc(false), |_| {});
    let name = "What is captured";
    let is = || value(&lab, Role::ComboBox, name);
    let says = || caption(&lab, name);
    assert_eq!(is(), "Automatic");
    assert!(says().starts_with("The game in front"), "{}", says());
    let next = || lab.press(Role::ComboBox, name, VK_DOWN);
    next();
    assert_eq!(is(), "1. Studio, 2560 × 1440");
    assert_eq!(says(), "All that is on it, games too.");
    assert_eq!(lab.stored().capture_source, r"screen:\\.\DISPLAY1");
    // A part drawn before stays in the list while it is the choice.
    let mut s = lab.stored();
    s.capture_source = r"part:\\.\DISPLAY2:100,200,1280,720".into();
    vanta_core::settings::persist_settings(&lab.dir, &s).unwrap();
    capture_page::shown_again();
    wait(&lab.ui, 200);
    assert!(is().ends_with("on screen 2"), "{}", is());
    // Its screen is taken away.
    capture_sources::use_fake(Some(shown(1)));
    capture_page::shown_again();
    wait(&lab.ui, 200);
    assert!(
        says().starts_with("Its screen isn't connected"),
        "{}",
        says()
    );
    // A window is chosen for as long as it is there, and never kept: the
    // number is another window's the next time.
    capture_sources::set(&vanta_capture::source::Pin::Window(0x52));
    wait(&lab.ui, 200);
    assert!(is().contains("Letters"), "{}", is());
    assert!(says().starts_with("This window alone"), "{}", says());
    assert!(!lab.stored().capture_source.contains("82"));
}

/// A window that opened anywhere made the page again: a list that was open
/// on it closed, a slider was let go of.
#[test]
fn another_window_waits_until_nothing_on_the_page_is_open() {
    let _only = common::exclusive();
    let lab = open("windows", new_pc(false), |_| {});
    let list = || lab.get(Role::ComboBox, "What is captured");
    let made = list();
    lab.press(Role::ComboBox, "What is captured", VK_F4);
    let is_open = || lab.get(Role::ComboBox, "What is captured").expanded;
    assert_eq!(is_open(), Some(true));
    let mut there = shown(2);
    there.windows.push((0x53, "Atlas".into()));
    capture_sources::use_fake(Some(there));
    capture_sources::windows_changed();
    wait(&lab.ui, 700);
    assert_eq!(list().node, made.node, "it is as it was");
    assert_eq!(is_open(), Some(true));
    // Closed: the page has the new one.
    lab.key(VK_ESCAPE);
    wait(&lab.ui, 900);
    assert_ne!(list().node, made.node);
    lab.press(Role::ComboBox, "What is captured", VK_END);
    let value = value(&lab, Role::ComboBox, "What is captured");
    assert!(value.contains("Atlas"), "{value}");
}

fn tested(missed: u32, off: Option<f32>) -> Tested {
    Tested {
        made: Running {
            width: 2560,
            height: 1440,
            fps: 60,
            bitrate: 20_000_000,
            codec: Codec::H264,
            hdr: false,
            software: false,
            tracks: 3,
            memory: true,
            seconds: 10,
        },
        video: Checked { fps: 59.94, missed },
        off,
    }
}

#[test]
fn a_test_recording_tells_how_it_went() {
    let _only = common::exclusive();
    let lab = open("test", new_pc(false), |_| {});
    let go = "Record 10 seconds";
    assert!(caption(&lab, "Test recording").starts_with("10 seconds of this screen"));
    assert!(!is_there(&lab, "Dropped frames"), "nothing before it ran");
    capture_test::use_fake(Some(|_| Ok(tested(0, Some(-6.2)))));
    lab.press(Role::Button, go, VK_RETURN);
    wait(&lab.ui, 200);
    assert_eq!(
        caption(&lab, "Frames a second"),
        "\u{200e}60\u{200e} were asked for."
    );
    assert_eq!(caption(&lab, "Encoder"), "The graphics card made it.");
    assert_eq!(caption(&lab, "Dropped frames"), "Every one was in time.");
    let together = "This far apart they sound together.";
    assert_eq!(caption(&lab, "Sound and picture"), together);
    // The figures are seen at the rows' ends, not only read.
    lab.scroll().scroll_to((0.0, 10_000.0), false);
    settle(&lab.ui);
    wait(&lab.ui, 300);
    let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
    for name in ["Frames a second", "Encoder", "Dropped frames"] {
        let all = lab.elements();
        let (_, r) = all.iter().find(|(a, _)| a.name == name).unwrap();
        let k = image.width as f32 / lab.s.window().size().0;
        assert!((r.y + r.h) * k <= image.height as f32, "{name} is in view");
        let px = |v: f32| (v * k) as i32;
        let (from, to) = (px(r.x + r.w - 60.0), px(r.x + r.w - 8.0));
        let bright = (px(r.y)..px(r.y + r.h))
            .flat_map(|y| (from..to).map(move |x| (x, y)))
            .filter(|&(x, y)| image.at(x, y)[..3].iter().all(|c| *c > 180))
            .count();
        assert!(bright > 8, "{name}: {bright} bright pixels at its end");
    }
    // Frames were lost, and nothing is heard in it.
    capture_test::use_fake(Some(|_| Ok(tested(12, None))));
    lab.press(Role::Button, go, VK_RETURN);
    wait(&lab.ui, 200);
    assert!(caption(&lab, "Dropped frames").starts_with("12 came too late."));
    assert!(!is_there(&lab, "Sound and picture"));
    // It did not come to anything.
    capture_test::use_fake(Some(|_| Err(NoTest::Drive)));
    lab.press(Role::Button, go, VK_RETURN);
    wait(&lab.ui, 200);
    assert!(caption(&lab, "Test recording").starts_with("The drive is full"));
    // Not beside a recording.
    recorder_host::use_fake(Some(Status {
        state: State::Recording,
        ..Status::default()
    }));
    capture_page::shown_again();
    wait(&lab.ui, 200);
    assert_eq!(caption(&lab, "Test recording"), "Not while you record.");
    assert!(!lab.get(Role::Button, go).enabled);
    capture_test::use_fake(None);
}

#[test]
fn a_recording_begins_and_goes_on_as_one_chooses() {
    let _only = common::exclusive();
    let lab = open("control", new_pc(false), |_| {});
    let (count, split) = ("Countdown", "Split long recordings");
    let soon = "A recording begins as soon as you ask for it.";
    assert_eq!(caption(&lab, count), soon);
    lab.press(Role::ComboBox, count, VK_DOWN);
    assert_eq!(lab.stored().capture_countdown, 3);
    assert!(caption(&lab, count).starts_with("On the screen, never in the video."));
    lab.press(Role::ComboBox, split, VK_END);
    assert_eq!(lab.stored().capture_split, 60);
    assert_eq!(value(&lab, Role::ComboBox, split), "Every 60 minutes");
    assert!(caption(&lab, split).starts_with("It goes on in another file"));

    // The apps are listed once they are asked for.
    let (auto, choose) = ("Record by itself", "Choose…, Another app to record");
    assert!(lab.find(Role::Switch, "Ride").is_none());
    lab.press(Role::Switch, auto, VK_SPACE);
    wait(&lab.ui, 300);
    assert_eq!(said(&lab, "Ride"), "Recorded when you ask");
    lab.press(Role::Switch, "Ride", VK_SPACE);
    assert_eq!(said(&lab, "Ride"), "Recorded by itself");
    capture_control::add_app(r"E:\Draw\draw.exe");
    wait(&lab.ui, 300);
    assert!(lab.is_on("draw") && lab.is_on("Ride") && !lab.is_on("Chat"));
    assert!(lab.find(Role::Button, choose).is_some());
    let s = lab.stored();
    assert_eq!(s.capture_record_apps, [APPS[1].0, r"E:\Draw\draw.exe"]);
    assert_eq!(capture_control::apps(&s).len(), 2);
    lab.press(Role::Switch, auto, VK_SPACE);
    wait(&lab.ui, 300);
    let s = lab.stored();
    assert_eq!(
        (s.capture_record_apps.len(), s.capture_record_auto),
        (2, false)
    );
    assert!(lab.find(Role::Switch, "Ride").is_none());

    for name in ["Dot on the screen", "Do not disturb while recording"] {
        assert!(!lab.is_on(name), "{name}");
        lab.press(Role::Switch, name, VK_SPACE);
    }
    let s = lab.stored();
    assert!(s.capture_dot && s.capture_quiet);
}

/// Nothing goes into a game here: only what the page asks and keeps.
#[test]
fn a_game_is_captured_from_inside_only_after_a_warning() {
    let _only = common::exclusive();
    capture_inside::use_fake(false);
    let inside = "Capture from inside the game (experimental)";
    let lab = open("inside-none", new_pc(false), |_| {});
    let is_built = cfg!(feature = "game-hook");
    assert_eq!(lab.find(Role::Switch, inside).is_some(), is_built);
    drop(lab);

    capture_inside::use_fake(true);
    let lab = open("inside", new_pc(false), |_| {});
    assert!(!lab.is_on(inside));
    assert!(said(&lab, inside).contains("anti-cheat"));
    assert!(lab.find(Role::Switch, "Ride").is_none());
    lab.press(Role::Switch, inside, VK_SPACE);
    wait(&lab.ui, 300);
    assert_eq!(said(&lab, "Ride"), "The ordinary way");

    // It asks first, and nothing is chosen until it is told to.
    let games = |lab: &Lab| capture_inside::games(&lab.stored());
    lab.press(Role::Switch, "Ride", VK_SPACE);
    wait(&lab.ui, 600);
    let asked = lab.get(Role::Dialog, "Capture Ride from inside?");
    assert!(asked.description.contains("your account may be banned"));
    assert!(games(&lab).is_empty());
    lab.press(Role::Button, "Cancel", VK_RETURN);
    wait(&lab.ui, 400);
    assert!(!lab.is_on("Ride") && games(&lab).is_empty());
    assert!(lab.find(Role::Button, "Hold to turn on").is_none());

    // Held to confirm.
    lab.press(Role::Switch, "Ride", VK_SPACE);
    wait(&lab.ui, 600);
    lab.press(Role::Button, "Hold to turn on", VK_RETURN);
    wait(&lab.ui, 400);
    assert!(games(&lab).is_empty(), "a tap is not enough");
    lab.hold(Role::Button, "Hold to turn on", VK_SPACE);
    wait(&lab.ui, 600);
    assert_eq!(said(&lab, "Ride"), "From inside, when it can be");
    assert_eq!(games(&lab), [APPS[1].0]);

    // One that is watched over is not listed, and refused when pointed out.
    capture_inside::add_game(r"E:\Tactics\cs2.exe");
    wait(&lab.ui, 600);
    let told = lab.get(Role::Dialog, "cs2 isn't captured from inside");
    assert!(told.description.contains("the ordinary way"));
    lab.press(Role::Button, "OK", VK_RETURN);
    wait(&lab.ui, 400);
    assert!(lab.find(Role::Switch, "cs2").is_none());
    assert_eq!(games(&lab).len(), 1);

    // Off again at once, without a question.
    lab.press(Role::Switch, "Ride", VK_SPACE);
    wait(&lab.ui, 300);
    assert!(games(&lab).is_empty() && !lab.is_on("Ride"));
    capture_inside::use_fake(false);
}

/// The webcams are made up: none is looked for, and none turned on.
#[test]
fn the_webcam_the_clicks_and_the_keys_are_as_one_chooses() {
    let _only = common::exclusive();
    capture_over::use_fake(Some(Vec::new()));
    let lab = open("over", new_pc(false), |_| {});
    let (webcam, camera) = ("Webcam", "Camera");
    assert!(capture_over::over(&lab.stored()).is_empty());
    assert!(lab.find(Role::ComboBox, camera).is_none());
    lab.press(Role::Switch, webcam, VK_SPACE);
    wait(&lab.ui, 400);
    assert_eq!(caption(&lab, camera), "No camera is connected.");

    // Two are connected, and the page is opened again.
    let two = [("one", "Desk camera"), ("two", "Small camera")];
    let two = two.map(|(link, name)| (link.to_owned(), name.to_owned()));
    capture_over::use_fake(Some(two.to_vec()));
    drop(lab);
    let lab = open("over-two", new_pc(false), |s| s.capture_webcam = true);
    wait(&lab.ui, 400);
    assert_eq!(value(&lab, Role::ComboBox, camera), "Desk camera");
    let on = "It is on only while a recording runs.";
    assert_eq!(caption(&lab, camera), on);
    // The first there is, until one is chosen.
    let link = |lab: &Lab| capture_over::over(&lab.stored()).webcam.unwrap().link;
    assert_eq!(link(&lab), "");
    lab.press(Role::ComboBox, camera, VK_DOWN);
    assert_eq!(value(&lab, Role::ComboBox, camera), "Small camera");
    assert_eq!(link(&lab), "two");

    lab.press(Role::ComboBox, "Corner", VK_HOME);
    assert_eq!(caption(&lab, "Size"), "A quarter of the video's height.");
    lab.press(Role::RadioButton, "Medium", VK_RIGHT);
    lab.press(Role::RadioButton, "Rounded", VK_RIGHT);
    lab.press(Role::Switch, "Mirrored", VK_SPACE);
    let all = Webcam {
        link: "two".into(),
        corner: Corner::TopLeft,
        large: Large::Large,
        circle: true,
        mirror: true,
    };
    assert_eq!(capture_over::over(&lab.stored()).webcam, Some(all));

    // What the keys show is said before they are shown.
    let keys = "Keys you press";
    assert!(said(&lab, keys).contains("passwords too"));
    for name in ["Mouse clicks", keys] {
        assert!(!lab.is_on(name), "{name}");
        lab.press(Role::Switch, name, VK_SPACE);
    }
    let over = capture_over::over(&lab.stored());
    assert!(over.clicks && over.keys);
    drop(lab);

    // The one chosen is unplugged.
    capture_over::use_fake(Some(two[..1].to_vec()));
    let lab = open("over-gone", new_pc(false), |s| {
        s.capture_webcam = true;
        s.capture_webcam_link = "two".into();
    });
    let gone = "The one you chose isn't connected.";
    wait(&lab.ui, 400);
    assert_eq!(caption(&lab, camera), gone);
    assert_eq!(link(&lab), "two");
    lab.press(Role::Switch, webcam, VK_SPACE);
    wait(&lab.ui, 300);
    assert!(lab.find(Role::ComboBox, camera).is_none());
    assert!(capture_over::over(&lab.stored()).is_empty());
    capture_over::use_fake(None);
}

/// Windows' own is a made-up one here.
#[test]
fn do_not_disturb_is_on_while_a_recording_runs_and_then_as_it_was() {
    let _only = common::exclusive();
    let lab = open("quiet", new_pc(false), |s| s.capture_quiet = true);
    let windows = Rc::new(Cell::new(false));
    capture_quiet::use_fake(Some(Rc::clone(&windows)));
    let is = |state| {
        recorder_host::use_fake(Some(Status {
            state,
            ..Status::default()
        }));
        capture_quiet::again();
        windows.get()
    };
    assert!(!is(State::Keeping));
    assert!(is(State::Recording) && is(State::Held));
    assert!(!is(State::Keeping));
    // Turned off in the middle of one.
    assert!(is(State::Recording));
    lab.press(Role::Switch, "Do not disturb while recording", VK_SPACE);
    assert!(!windows.get());
    lab.press(Role::Switch, "Do not disturb while recording", VK_SPACE);
    assert!(windows.get());
    // A VANTA that crashed left it on.
    let notes = || {
        let files = std::fs::read_dir(&lab.dir).unwrap().flatten();
        files
            .filter(|f| f.file_name() == "do not disturb.txt")
            .count()
    };
    assert_eq!(notes(), 1);
    capture_quiet::start();
    assert_eq!((windows.get(), notes()), (false, 0));
    // The user's own stays.
    windows.set(true);
    assert!(is(State::Recording) && is(State::Off));
    assert_eq!(notes(), 0);
    capture_quiet::use_fake(None);
}

#[test]
fn the_seconds_and_the_dot_are_on_the_screen_and_in_no_capture() {
    let _only = common::exclusive();
    let lab = open("signs", new_pc(false), |s| s.capture_dot = true);
    let screen = RECT {
        left: 0,
        top: 0,
        right: 800,
        bottom: 600,
    };
    capture_signs::use_fake(Some(capture_signs::Place {
        screen,
        scale: 1.0,
        taken: screen,
    }));
    let is = |state, counts| {
        recorder_host::use_fake(Some(Status {
            state,
            counts,
            ..Status::default()
        }));
        capture_signs::follow(&|| Ok(Rc::clone(&lab.ui))).unwrap()
    };
    // What it says, and where it is.
    let sign = || {
        let (window, said) = capture_signs::window()?;
        let hwnd = window.hwnd().unwrap();
        let (mut kind, mut at) = (0, RECT::default());
        // SAFETY: a window of this thread, and valid out pointers.
        unsafe {
            GetWindowDisplayAffinity(hwnd, &mut kind).unwrap();
            GetWindowRect(hwnd, &mut at).unwrap();
        }
        assert_eq!(kind, WDA_EXCLUDEFROMCAPTURE.0);
        assert!(window.visible() && window.click_through());
        let said = said.unwrap();
        let said = said.elements.iter();
        let said = said.map(|e| &e.access).find(|a| a.role == Role::Status);
        Some((said.unwrap().name.clone(), at))
    };
    let now = Instant::now();
    assert!(is(State::Keeping, Some(now + Duration::from_secs(2))));
    let (said, at) = sign().unwrap();
    assert_eq!(said, "Recording in 2");
    assert_eq!((at.left + at.right, at.top + at.bottom), (800, 600));
    assert!(lab.until(2, move || sign().unwrap().0 == "Recording in 1"));
    // It is called off, and begins at last.
    assert!(!is(State::Keeping, None));
    assert!(sign().is_none() && !capture_signs::showing());
    assert!(is(State::Recording, None));
    let (said, at) = sign().unwrap();
    assert_eq!(said, "Now recording");
    assert_eq!((at.right, at.top), (788, 12));
    // Whole, and round.
    wait(&lab.ui, 400);
    let image = sign_image();
    let (w, h) = (image.width, image.height);
    assert_eq!((w, h), (16, 16));
    let [red, green, _] = image.rgb(w / 2, h / 2);
    assert!(red > 200 && green < 120, "{red} {green}");
    for (x, y) in [(0, h / 2), (w / 2, 0), (3, 3), (0, 0)] {
        let far = image
            .rgb(x, y)
            .into_iter()
            .zip(image.rgb(w - 1 - x, h - 1 - y));
        let most = far.map(|(a, b)| a.abs_diff(b)).max();
        assert!(most < Some(40), "{x} {y}: {most:?}");
    }
    assert!(is(State::Held, None));
    assert_eq!(sign().unwrap().0, "Recording paused");
    lab.press(Role::Switch, "Dot on the screen", VK_SPACE);
    assert!(sign().is_none());
    assert!(!is(State::Recording, None));
    capture_signs::let_go();
    capture_signs::use_fake(None);
}

/// The page deletes nothing itself, and says what goes with the next file.
#[test]
fn what_a_limit_deletes_is_told_first() {
    let _only = common::exclusive();
    let lab = open("limits", new_pc(false), |_| {});
    let (most, long) = ("Keep at most", "Keep for");
    let by_age = "Nothing is deleted for its age.";
    assert_eq!(caption(&lab, most), "Nothing is deleted for its size.");
    assert_eq!(caption(&lab, long), by_age);

    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let mut shelf = Shelf::open(&lab.dir.join(capture_files::LIST));
    let old: Vec<_> = [3, 20, 40]
        .into_iter()
        .map(|days| {
            let path = lab.dir.join(format!("{days}.mp4"));
            std::fs::write(&path, vec![0; 2 << 20]).unwrap();
            shelf
                .add(&path, What::Clip, now - days * 24 * 60 * 60)
                .unwrap();
            path
        })
        .collect();
    lab.press(Role::ComboBox, most, VK_DOWN);
    assert_eq!(lab.stored().capture_keep_gb, 10);
    let about = "The oldest are deleted for good after that. Favourites stay.";
    assert_eq!(
        (caption(&lab, most), caption(&lab, long)),
        (about.into(), by_age.into())
    );
    lab.press(Role::ComboBox, long, VK_DOWN);
    assert_eq!(lab.stored().capture_keep_days, 7);
    assert_eq!(caption(&lab, long), about);
    let goes = "are deleted for good when the next is saved.";
    assert!(is_there(&lab, &format!("2 files, 4.00 MB in all, {goes}")));
    lab.press(Role::ComboBox, long, VK_DOWN);
    lab.press(Role::ComboBox, long, VK_DOWN);
    assert_eq!(lab.stored().capture_keep_days, 30);
    assert!(!is_there(&lab, goes));
    assert!(is_there(
        &lab,
        "1 file, 2.00 MB in all, is deleted for good when the next is saved."
    ));
    assert!(old.iter().all(|p| p.exists()));
}

#[test]
fn a_muted_or_missing_microphone_is_told() {
    let _only = common::exclusive();
    let told = |mic: Mic, on: bool| {
        let lab = open_with("mic", new_pc(false), mic, |s| s.capture_mic = on);
        said(&lab, "Microphone")
    };
    assert!(told(Mic::Muted, true).starts_with("Muted in Windows now"));
    assert!(!told(Mic::Muted, false).contains("in Windows now"));
    assert!(told(Mic::None, true).starts_with("Windows has none now"));
}

/// There is no recorder beside the tests: the page says that nothing
/// answered, and does not go on asking.
#[test]
fn until_the_card_answers_the_saved_codec_is_shown_and_nothing_is_promised() {
    let _only = common::exclusive();
    capture_video::use_fake(None);
    let lab = Lab::new("asking", pages::capture(), capture_page::content(), |s| {
        s.capture_preset = "custom".into();
        s.capture_codec = "hevc".into();
    });
    wait(&lab.ui, 300);
    let boxes = lab.all(Role::ComboBox);
    let codec = boxes.iter().find(|a| a.name == tr("Codec")).unwrap();
    assert_eq!(codec.value.as_deref(), Some("HEVC"));
    assert!(!codec.enabled);
    let silent = "The recorder didn't answer. An antivirus may be holding it back.";
    assert_eq!(caption(&lab, "Codec"), tr(silent));
    assert_eq!(caption(&lab, "A minute of a game"), tr(silent));
}

/// The first choice of a frame rate kept H.264 as the user's own for good.
#[test]
fn before_the_card_answers_no_option_is_offered_and_no_codec_kept() {
    let _only = common::exclusive();
    capture_video::use_fake(None);
    capture_quiet::use_fake(Some(Rc::default()));
    let lab = Lab::new("unknown", pages::capture(), capture_page::content(), |s| {
        s.capture_preset = "quality".into();
    });
    wait(&lab.ui, 300);
    let offered = |on: bool| {
        for (role, name) in [
            (Role::RadioButton, "1080p"),
            (Role::RadioButton, "60"),
            (Role::RadioButton, "High"),
            (Role::ComboBox, "Rate control"),
            (Role::Slider, "Quality number"),
            (Role::SpinButton, "Key frame interval"),
        ] {
            assert_eq!(lab.get(role, name).enabled, on, "{name}");
        }
    };
    offered(false);
    let silent = "The recorder didn't answer. An antivirus may be holding it back.";
    assert_eq!(caption(&lab, "Frame rate"), silent);
    // It answers.
    capture_video::use_fake(Some(new_pc(false)));
    capture_page::read_again();
    wait(&lab.ui, 500);
    offered(true);
    lab.press(Role::RadioButton, "60", VK_RIGHT);
    let s = lab.stored();
    assert_eq!((s.capture_preset.as_str(), s.capture_fps), ("custom", 120));
    assert_eq!(s.capture_codec, "hevc");
}

/// The page spoke of the main screen whatever was captured.
#[test]
fn another_choice_of_what_is_captured_is_measured_again() {
    let _only = common::exclusive();
    let lab = open("measured", new_pc(false), |_| {});
    assert!(caption(&lab, "Resolution").starts_with("Your screen is scaled down"));
    capture_video::use_fake(Some(Pc {
        part: true,
        ..pc(&["h264"], (1280, 720), 60, false)
    }));
    let name = r"\\.\DISPLAY2".into();
    capture_sources::set(&vanta_capture::source::Pin::Screen(name));
    wait(&lab.ui, 500);
    let size = caption(&lab, "Resolution");
    assert!(size.starts_with("As large as what you chose"), "{size}");
    assert!(caption(&lab, "A minute of a game").contains("1280 × 720"));
}

/// A change looked as if it were in the video being made, and emptied the
/// replay without a word.
#[test]
fn the_page_says_what_a_change_does_to_what_runs() {
    let _only = common::exclusive();
    let lab = open("runs", new_pc(false), |_| {});
    let said = |state, waits| {
        recorder_host::use_fake(Some(Status {
            state,
            waits,
            ..Status::default()
        }));
        capture_page::shown_again();
        [
            "You are recording. What you change",
            "The instant replay is keeping the last moments.",
            "The instant replay that runs saves clips as before this change.",
        ]
        .map(|words| is_there(&lab, words))
    };
    assert_eq!(said(State::Off, false), [false; 3]);
    assert_eq!(said(State::Recording, false), [true, false, false]);
    assert_eq!(said(State::Held, false), [true, false, false]);
    assert_eq!(said(State::Keeping, false), [false, true, false]);
    assert_eq!(said(State::Keeping, true), [false, true, true]);
    assert_eq!(said(State::Waiting, false), [false; 3]);
}

/// The switch was there and did nothing where Windows does not tell.
#[test]
fn a_do_not_disturb_that_windows_does_not_tell_of_is_not_offered() {
    let _only = common::exclusive();
    let lab = open("no-quiet", new_pc(false), |s| s.capture_quiet = true);
    let row = || lab.get(Role::Switch, "Do not disturb while recording");
    assert!(row().enabled);
    capture_quiet::heard(true);
    wait(&lab.ui, 100);
    assert!(!row().enabled && row().description.starts_with("Windows doesn't answer"));
    capture_quiet::heard(false);
    wait(&lab.ui, 100);
    assert!(row().enabled && row().description.starts_with("Windows' own is on"));
    capture_quiet::use_fake(None);
}

/// By hand: the recorder itself is asked (built before: `cargo build -p
/// vanta-capture-app`), and the page is for this PC.
#[test]
#[ignore = "asks this PC's graphics card"]
fn native_the_recorder_answers() {
    let _only = common::exclusive();
    let mine = std::env::current_exe().unwrap();
    let beside = mine.with_file_name("vanta-capture.exe");
    let built = mine.parent().unwrap().with_file_name("vanta-capture.exe");
    std::fs::copy(built, &beside).unwrap();
    capture_video::use_fake(None);
    let lab = Lab::new("native", pages::capture(), capture_page::content(), |_| {});
    let before = std::time::Instant::now();
    assert!(lab.until(20, || capture_video::pc().is_some()));
    eprintln!("{:?} after {:?}", capture_video::pc(), before.elapsed());
    wait(&lab.ui, 500);
    assert!(caption(&lab, "A minute of a game").contains(" × "));
    drop(lab);
    std::fs::remove_file(beside).unwrap();
}

/// By hand, while some app plays: Windows itself is asked for the apps with
/// sound and for the microphone. No name is printed.
#[test]
#[ignore = "asks Windows' own mixer; something must play"]
fn native_the_apps_that_play_are_listed() {
    let _only = common::exclusive();
    capture_video::use_fake(Some(new_pc(false)));
    capture_apps::use_fake(None);
    capture_sound::use_fake_mic(None);
    let lab = Lab::new("apps", pages::capture(), capture_page::content(), |s| {
        s.capture_listen = "but".into();
        // One with an icon of its own that every Windows has.
        s.capture_left_out = vec![r"C:\Windows\explorer.exe".into()];
    });
    assert!(
        lab.until(10, || capture_apps::listed(capture_apps::Of::Sound, &[])
            .iter()
            .any(|a| a.icon.is_some()))
    );
    wait(&lab.ui, 1000);
    let playing = capture_apps::listed(capture_apps::Of::Sound, &[]);
    let named = playing
        .iter()
        .filter(|a| !a.name.is_empty() && a.icon.is_some());
    eprintln!(
        "{} apps play, {} with name and icon",
        playing.len(),
        named.count()
    );
    for a in &playing {
        assert!(lab.is_on(&a.name));
    }
    let explorer = capture_apps::listed(
        capture_apps::Of::Sound,
        &[r"C:\Windows\explorer.exe".into()],
    );
    let explorer = explorer
        .iter()
        .find(|a| capture_apps::same(&a.path, "explorer.exe"));
    let name = &explorer.expect("left out").name;
    assert_ne!(name, "explorer", "its own name was not read");
    assert!(!lab.is_on(name));
    let says = said(&lab, "Microphone");
    assert_ne!(says, "Your voice, from the microphone Windows uses.");
}

/// Pictures of the page for the design gate: `VANTA_SHOTS=<folder> cargo
/// test -p vanta --test capture_page -- --ignored` (`VANTA_SHOTS_FEW`: two
/// looks).
#[test]
#[ignore = "writes pictures; run by hand"]
fn capture_page_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        if few && (language, theme) != ("en", "dark") && (language, theme) != ("ar", "light") {
            continue;
        }
        // The next UI of a thread waits for the last one's queue.
        let dir = dir.clone();
        let shots = move || look_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn capture_shots_files(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = open(&format!("files-{look}"), new_pc(false), |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.capture_container = "mkv".into();
        s.capture_names = "date".into();
        s.capture_names_kind = false;
        s.capture_folders = false;
        s.capture_keep_gb = 50;
    });
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let mut shelf = Shelf::open(&lab.dir.join(capture_files::LIST));
    for days in [3, 20, 40, 60, 80] {
        let path = lab.dir.join(format!("{days}.mp4"));
        std::fs::write(&path, vec![0; 2 << 20]).unwrap();
        let made = now - days * 24 * 60 * 60;
        shelf.add(&path, What::Clip, made).unwrap();
    }
    lab.press(Role::ComboBox, tr("Keep for"), VK_DOWN);
    capture_files::use_fake(Some(drive(1)));
    capture_files::set_folder(std::path::Path::new(
        r"E:\Videos and pictures\Recorded while playing\Clips of this year\VANTA",
    ));
    lab.scroll().scroll_to((0.0, 10_000.0), false);
    settle(&lab.ui);
    wait(&lab.ui, 400);
    let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
    std::fs::write(format!("{dir}/files-{look}.bmp"), image.bmp()).unwrap();
}

/// The replay's group: in games with one that runs, for chosen apps, and
/// half an hour on a drive that is not there.
fn replay_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let shot = |what: &str, state: State, gone: bool, change: &dyn Fn(&mut Settings)| {
        let lab = open(&format!("{what}-{look}"), new_pc(false), |s| {
            s.language = language.into();
            s.appearance = theme.into();
            s.capture_replay = true;
            change(s);
        });
        recorder_host::use_fake(Some(Status {
            state,
            ..Status::default()
        }));
        if gone {
            capture_files::use_fake(Some(Drive {
                is: There::Gone,
                ..drive(0)
            }));
            capture_replay::set_folder(std::path::Path::new(r"E:\Buffer"));
        }
        capture_page::shown_again();
        settle(&lab.ui);
        let row = lab.get(Role::Switch, tr("Instant replay"));
        let top = lab.rect(row.node).y - 160.0;
        lab.scroll().scroll_to((0.0, top), false);
        settle(&lab.ui);
        wait(&lab.ui, 400);
        let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{what}-{look}.bmp"), image.bmp()).unwrap();
    };
    shot("replay", State::Keeping, false, &|_| {});
    shot("replay-apps", State::Waiting, false, &|s| {
        s.capture_when = "apps".into();
        s.capture_apps = vec![APPS[1].0.into(), r"E:\Draw\draw.exe".into()];
    });
    shot("replay-gone", State::Failed, true, &|s| {
        s.capture_when = "always".into();
        s.capture_seconds = 1800;
        s.capture_keep = "drive".into();
    });
    recorder_host::use_fake(Some(Status::default()));
}

/// What is drawn over a video, all of it on.
fn extras_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let shot = |what: &str, first: (Role, &str), change: &dyn Fn(&mut Settings)| {
        let lab = open(&format!("{what}-{look}"), new_pc(what == "shots"), |s| {
            s.language = language.into();
            s.appearance = theme.into();
            change(s);
        });
        wait(&lab.ui, 400);
        let top = lab.rect(lab.get(first.0, tr(first.1)).node).y - 160.0;
        lab.scroll().scroll_to((0.0, top), false);
        settle(&lab.ui);
        wait(&lab.ui, 400);
        let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{what}-{look}.bmp"), image.bmp()).unwrap();
    };
    shot("control", (Role::ComboBox, "Countdown"), &|s| {
        s.capture_countdown = 3;
        s.capture_split = 30;
        s.capture_record_auto = true;
        s.capture_record_apps = vec![APPS[1].0.into()];
        s.capture_dot = true;
    });
    capture_over::use_fake(Some(vec![("one".into(), "HD Webcam".into())]));
    shot("over", (Role::Switch, "Webcam"), &|s| {
        s.capture_webcam = true;
        s.capture_webcam_circle = true;
        s.capture_clicks = true;
    });
    capture_over::use_fake(Some(Vec::new()));
    shot("over-none", (Role::Switch, "Webcam"), &|s| {
        s.capture_webcam = true;
    });
    capture_over::use_fake(None);
    shot("shots", (Role::RadioButton, "PNG"), &|s| {
        s.capture_shot_kind = "webp".into();
        s.capture_shot_hdr = true;
    });
}

/// The games captured from inside, and what is asked before one is.
#[test]
#[ignore = "writes pictures; run by hand"]
fn capture_inside_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let few = std::env::var_os("VANTA_SHOTS_FEW").is_some();
    let _only = common::exclusive();
    let all = [
        ("ar", "light"),
        ("en", "dark"),
        ("ar", "dark"),
        ("en", "light"),
    ];
    for (language, theme) in all.into_iter().take(if few { 2 } else { 4 }) {
        let dir = dir.clone();
        let shots = move || inside_shots(&dir, language, theme);
        std::thread::spawn(shots).join().unwrap();
    }
}

fn inside_shots(dir: &str, language: &str, theme: &str) {
    capture_inside::use_fake(true);
    let look = format!("{language}-{theme}");
    let inside = "Capture from inside the game (experimental)";
    let lab = open(&format!("inside-{look}"), new_pc(false), |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.capture_inside_apps = vec![APPS[1].0.into()];
    });
    let shot = |what: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 600);
        let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
        std::fs::write(format!("{dir}/{what}-{look}.bmp"), image.bmp()).unwrap();
    };
    lab.scroll().scroll_to((0.0, f32::MAX), false);
    shot("inside-off");
    lab.press(Role::Switch, tr(inside), VK_SPACE);
    wait(&lab.ui, 400);
    lab.scroll().scroll_to((0.0, f32::MAX), false);
    shot("inside-on");
    lab.press(Role::Switch, "Chat", VK_SPACE);
    shot("inside-asks");
    lab.press(Role::Button, tr("Cancel"), VK_RETURN);
    wait(&lab.ui, 400);
    capture_inside::add_game(r"E:\Tactics\cs2.exe");
    shot("inside-refuses");
    capture_inside::use_fake(false);
}

/// A picture of the sign on the screen. Windows leaves it out of every
/// capture, this one too, so it is shown to captures from here on.
fn sign_image() -> common::Image {
    let (window, _) = capture_signs::window().unwrap();
    let hwnd = window.hwnd().unwrap();
    // SAFETY: a window of this thread.
    unsafe { SetWindowDisplayAffinity(hwnd, WDA_NONE).unwrap() };
    common::capture(hwnd, true).unwrap()
}

/// The seconds before a recording, and the dot while one runs and while it
/// is paused.
fn signs_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let lab = open(&format!("signs-{look}"), new_pc(false), |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.capture_dot = true;
    });
    let soon = Instant::now() + Duration::from_secs(3);
    for (what, state, counts) in [
        ("seconds", State::Keeping, Some(soon)),
        ("dot", State::Recording, None),
        ("held", State::Held, None),
    ] {
        recorder_host::use_fake(Some(Status {
            state,
            counts,
            ..Status::default()
        }));
        capture_signs::follow(&|| Ok(Rc::clone(&lab.ui))).unwrap();
        settle(&lab.ui);
        wait(&lab.ui, 500);
        std::fs::write(format!("{dir}/sign-{what}-{look}.bmp"), sign_image().bmp()).unwrap();
    }
    capture_signs::let_go();
    recorder_host::use_fake(Some(Status::default()));
}

/// The test recording's card, while it runs and after it.
#[test]
#[ignore = "writes pictures; run by hand"]
fn test_recording_shots() {
    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        let dir = dir.clone();
        let shots = move || {
            let look = format!("{language}-{theme}");
            let lab = open(&format!("test-{look}"), new_pc(false), |s| {
                s.language = language.into();
                s.appearance = theme.into();
            });
            for (test, what) in [
                (Test::Runs, "test-runs"),
                (Test::Done(tested(7, Some(-6.2))), "test"),
            ] {
                capture_test::set(test);
                wait(&lab.ui, 300);
                lab.scroll().scroll_to((0.0, 10_000.0), false);
                wait(&lab.ui, 400);
                let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
                std::fs::write(format!("{dir}/{what}-{look}.bmp"), image.bmp()).unwrap();
            }
            capture_test::set(Test::Never);
        };
        std::thread::spawn(shots).join().unwrap();
    }
}

fn look_shots(dir: &str, language: &str, theme: &str) {
    let look = format!("{language}-{theme}");
    let shots = |what: &str, pc: Pc, change: &dyn Fn(&mut Settings), down: bool| {
        let mic = match what {
            "apps" => Mic::Muted,
            "bitrate" => Mic::None,
            _ => Mic::There("Headset Microphone".into()),
        };
        let lab = open_with(&format!("{what}-{look}"), pc, mic, |s| {
            s.language = language.into();
            s.appearance = theme.into();
            change(s);
        });
        let write = |name: &str| {
            settle(&lab.ui);
            wait(&lab.ui, 300);
            let hwnd = lab.s.window().hwnd().unwrap();
            let image = common::capture(hwnd, true).unwrap();
            std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
        };
        write(what);
        if down {
            lab.scroll().scroll_to((0.0, 10_000.0), false);
            write(&format!("{what}-end"));
        }
    };
    shots("top", new_pc(false), &|_| {}, true);
    shots(
        "bitrate",
        new_pc(true),
        &|s| {
            s.capture_preset = "custom".into();
            s.capture_rate = "vbr".into();
            s.capture_bitrate = 50;
            s.capture_fps = 0;
            s.capture_hdr = true;
        },
        true,
    );
    shots(
        "apps",
        new_pc(false),
        &|s| {
            s.capture_listen = "but".into();
            s.capture_left_out = vec![APPS[0].0.into()];
            s.capture_apart = false;
        },
        true,
    );
    // A long path on a full drive, everything else than usual, and old ones
    // to delete.
    capture_shots_files(dir, language, theme);
    replay_shots(dir, language, theme);
    extras_shots(dir, language, theme);
    signs_shots(dir, language, theme);
    let old = pc(&[], (1920, 1080), 60, false);
    shots("software", old, &|s| s.capture_sound = false, true);

    // Before the recorder answers: there is none beside the tests.
    capture_video::use_fake(None);
    let lab = Lab::new(
        &format!("asking-{look}"),
        pages::capture(),
        capture_page::content(),
        |s| {
            s.language = language.into();
            s.appearance = theme.into();
            s.capture_preset = "custom".into();
            s.capture_codec = "hevc".into();
        },
    );
    wait(&lab.ui, 400);
    let image = common::capture(lab.s.window().hwnd().unwrap(), true).unwrap();
    std::fs::write(format!("{dir}/asking-{look}.bmp"), image.bmp()).unwrap();
    drop(lab);

    // The smallest window.
    let lab = open(&format!("small-{look}"), new_pc(true), |s| {
        s.language = language.into();
        s.appearance = theme.into();
        s.capture_hdr = true;
        s.capture_fps = 120;
    });
    let hwnd = lab.s.window().hwnd().unwrap();
    let k = lab.s.window().scale();
    let (w, h) = vanta::home::tokens::WINDOW_MIN;
    // SAFETY: the test's own window, resized on its own thread.
    unsafe {
        let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
        SetWindowPos(hwnd, None, 0, 0, (w * k) as i32, (h * k) as i32, flags).unwrap();
    }
    let write = |name: &str| {
        settle(&lab.ui);
        wait(&lab.ui, 400);
        let image = common::capture(hwnd, true).unwrap();
        std::fs::write(format!("{dir}/{name}-{look}.bmp"), image.bmp()).unwrap();
    };
    write("small");
    lab.scroll().scroll_to((0.0, 10_000.0), false);
    write("small-end");
}
