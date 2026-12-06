//! Features that fight each other: something VANTA does that another
//! program on the PC also does (two programs painting the taskbar, two
//! video backgrounds, two docks, two programs setting the screen's colour
//! curve). Checked every few seconds on a thread from what is on in
//! VANTA and what is running; the pages show what it finds and how to
//! settle it.

use crate::lock_ext::LockSafe;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// One clash, in the words the pages show (English keys, translated there).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The other program, as people know it.
    pub program: &'static str,
    /// What clashes and what to do about it.
    pub detail: &'static str,
}

/// What is on in VANTA (the part that can clash). `dock` and
/// `screen_colours` are filled in by the check itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Using {
    pub taskbar_look: bool,
    pub video_background: bool,
    pub picture_background: bool,
    pub dock: bool,
    pub screen_colours: bool,
}

/// Programs that do the same job, by their process names (lower case).
const RIVALS: &[(&str, &str, Field, &str)] = &[
    (
        "translucenttb.exe",
        "TranslucentTB",
        Field::Taskbar,
        "It also paints the taskbar, so the two take turns and it flickers. Close it, or set VANTA's taskbar look to Normal.",
    ),
    (
        "windhawk.exe",
        "Windhawk",
        Field::Taskbar,
        "If one of its mods styles the taskbar, the two fight over it. Turn that mod off, or set VANTA's taskbar look to Normal.",
    ),
    (
        "startallbackcfg.exe",
        "StartAllBack",
        Field::Taskbar,
        "It replaces the taskbar, so VANTA's taskbar look can't reach it. Set VANTA's taskbar look to Normal while it's in use.",
    ),
    (
        "lively.exe",
        "Lively Wallpaper",
        Field::Background,
        "It also plays a background behind the desktop icons; only one can show. Close it, or turn off VANTA's video background.",
    ),
    (
        "wallpaper32.exe",
        "Wallpaper Engine",
        Field::Video,
        "Its background and VANTA's video background cover each other. Use one of them.",
    ),
    (
        "wallpaper64.exe",
        "Wallpaper Engine",
        Field::Video,
        "Its background and VANTA's video background cover each other. Use one of them.",
    ),
    (
        "rocketdock.exe",
        "RocketDock",
        Field::Dock,
        "Two docks on one screen sit on top of each other. Close one of them.",
    ),
    (
        "objectdock.exe",
        "ObjectDock",
        Field::Dock,
        "Two docks on one screen sit on top of each other. Close one of them.",
    ),
    (
        "nexus.exe",
        "Winstep Nexus",
        Field::Dock,
        "Two docks on one screen sit on top of each other. Close one of them.",
    ),
    (
        "flux.exe",
        "f.lux",
        Field::Colours,
        "It sets the screen's colour curve too, so your adjustments in Screen light and colour are undone. Close it, or reset those adjustments.",
    ),
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Taskbar,
    /// Any background (picture or video).
    Background,
    Video,
    Dock,
    Colours,
}

fn applies(f: Field, u: &Using) -> bool {
    match f {
        Field::Taskbar => u.taskbar_look,
        Field::Background => u.video_background || u.picture_background,
        Field::Video => u.video_background,
        Field::Dock => u.dock,
        Field::Colours => u.screen_colours,
    }
}

/// The clashes for what is on and the processes running (lower-case names).
pub fn find(using: &Using, running: &[String]) -> Vec<Conflict> {
    let mut out: Vec<Conflict> = Vec::new();
    for (exe, program, field, detail) in RIVALS {
        if applies(*field, using)
            && running.iter().any(|r| r == exe)
            && !out.iter().any(|c| c.program == *program)
        {
            out.push(Conflict { program, detail });
        }
    }
    out
}

struct Shared {
    using: Using,
    found: Vec<Conflict>,
    last: Option<Instant>,
    busy: bool,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    using: Using {
        taskbar_look: false,
        video_background: false,
        picture_background: false,
        dock: false,
        screen_colours: false,
    },
    found: Vec::new(),
    last: None,
    busy: false,
});

/// Notes what is on now (each frame is fine: nothing is looked up).
pub fn refresh(using: Using) {
    let mut s = SHARED.lock_safe();
    if s.using != using {
        s.using = using;
        s.last = None;
    }
}

/// What the last check found. A page showing it calls this each frame;
/// the running programs are looked at again every few seconds, on a
/// thread, only while it does.
pub fn current() -> Vec<Conflict> {
    check_if_due();
    SHARED.lock_safe().found.clone()
}

fn check_if_due() {
    let mut s = SHARED.lock_safe();
    let due = s.last.is_none_or(|t| t.elapsed() > Duration::from_secs(5));
    if !due || s.busy {
        return;
    }
    let using = s.using.clone();
    s.busy = true;
    s.last = Some(Instant::now());
    drop(s);
    let _ = std::thread::Builder::new()
        .name("conflicts".into())
        .spawn(move || {
            // The two that cost a disk read are looked up here, not by
            // the caller each frame.
            let mut using = using;
            using.dock = crate::dock_link::enabled();
            using.screen_colours = crate::windows::aesthetics_page::data_dir()
                .and_then(|d| std::fs::read_to_string(d.join("screen-colours.json")).ok())
                .is_some_and(|t| t.trim().len() > 2);
            let running = running_names();
            let found = find(&using, &running);
            let mut s = SHARED.lock_safe();
            s.found = found;
            s.busy = false;
        });
}

fn running_names() -> Vec<String> {
    let mut reader = tzt_core::process_list::ProcessReader::default();
    reader
        .read()
        .map(|list| {
            list.into_iter()
                .map(|p| p.name.to_ascii_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rival_counts_only_while_the_same_feature_is_on() {
        let running = vec!["translucenttb.exe".to_string(), "flux.exe".to_string()];
        let off = Using::default();
        assert!(find(&off, &running).is_empty());
        let on = Using {
            taskbar_look: true,
            ..Using::default()
        };
        let got = find(&on, &running);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].program, "TranslucentTB");
    }

    #[test]
    fn one_program_is_named_once() {
        let running = vec!["wallpaper32.exe".to_string(), "wallpaper64.exe".to_string()];
        let on = Using {
            video_background: true,
            ..Using::default()
        };
        assert_eq!(find(&on, &running).len(), 1);
    }
}
