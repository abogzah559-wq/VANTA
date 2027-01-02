//! Windows' own background given through the ledger (`07` P3.1) on a real
//! Windows 11: the lab VM only (`VANTA_VM=1`), one step at a time
//! (`VANTA_STEP`), by a script that takes a picture of the screen between
//! the steps. Each step prints what Windows reads back.
//!
//! Steps: `picture` (a red picture on every screen, Fill), `slideshow`
//! (an album of two, a minute each, in order), `picture-again` (blue:
//! the slideshow ends), `undo` (what Windows showed before the first step,
//! as read then).
//!
//! The video's steps only write the settings in `<lab>\data`, where the
//! script's `vanta-video` reads them: `video` (Windows' own video, Fill,
//! silent), `video-adjust` (dimmed, blurred and tinted), `video-fit` (Fit:
//! bars), `video-plain` (as it is again).
//!
//! The clean desktop's (`07` P3.6), through the Desktop page's own way:
//! `names-off` and `names-on` (the names under the icons; on takes back
//! what off did), `arrows-off` and `arrows-on` (the shortcut arrows,
//! each through Windows' prompt, which the script answers: `VANTA_EXE`
//! names the `vanta.exe` copied there), `explorer` (Restart Explorer:
//! Explorer is back, its icon cache made again).
//!
//! The smart pause's (`07` P3.4): `pause` plays Windows' own video through
//! VANTA's supervisor in this process (`vanta-video.exe` beside the test):
//! at 40 % it plays on, its own share of the processors left out; then
//! every processor is kept busy until it pauses, and let go until it plays;
//! then the screens are turned off until it pauses again, and the step
//! waits for them to be woken (the script presses a key). The VM decodes
//! the video in software, which keeps most of the processors whatever
//! else runs, so the load's step is at the lowest level, 10 %, and back
//! at 40 % once paused (the VM's own background stays near 10 %).
//!
//! How the video is drawn (`07` P3.5): `quality` plays videos the same way
//! and reads the player's log: the frames drawn a second of a 720p video
//! made here, at its own 30 and capped at 5 (Windows' own is 4500 by 3000:
//! decoded in software here, about 5 a second); a 1080p one at the
//! screen's size and at 720 lines, blurred (the script takes a picture of
//! each: the blur the same); then a video made here, marked HDR, with
//! `VANTA_VIDEO_HDR=1` (the VM has no HDR screen): in HDR frames, then the
//! HDR switch off starts the player again in SDR (a picture of each).
#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "support/video.rs"]
mod video;

use std::path::{Path, PathBuf};

use vanta_core::desktop::Source;
use vanta_core::desktop_background::{screens, DesktopBackground, Fit};
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{Album, Change, Edit, Ledger, System, Target, Value};

/// Where the steps keep their pictures, the ledger and the first reading.
fn lab() -> PathBuf {
    let dir = PathBuf::from(std::env::var("VANTA_LAB_DIR").expect("VANTA_LAB_DIR"));
    std::fs::create_dir_all(dir.join("album")).unwrap();
    dir
}

fn picture(path: &Path, rgb: [u8; 3]) -> String {
    image::RgbImage::from_pixel(320, 180, image::Rgb(rgb))
        .save(path)
        .unwrap();
    path.display().to_string()
}

fn on_every_screen(path: &str, fit: Fit) -> Value {
    Value::Desktop {
        pictures: screens()
            .into_iter()
            .map(|s| (s.id, path.to_owned()))
            .collect(),
        fit: fit.position(),
        slideshow: None,
        spotlight: false,
    }
}

/// A video Windows itself carries (its first start's).
const WINDOWS_VIDEO: &str = r"C:\Windows\SystemApps\Microsoft.Windows.CloudExperienceHost_cw5n1h2txyewy\media\oobe-intro.mp4";

/// Changes the settings the player reads (`<lab>\data`).
fn video_settings(dir: &Path, change: impl FnOnce(&mut vanta_core::settings::Settings)) {
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let mut s = vanta_core::settings::load_settings(&data);
    change(&mut s);
    vanta_core::settings::persist_settings(&data, &s).unwrap();
    println!(
        "settings: {:?} {:?} dim {} blur {} tint {:?}",
        s.desktop.source, s.desktop.video, s.picture_dim, s.desktop.blur, s.desktop.tint
    );
}

/// Gives `value` through the ledger and reads Windows back.
fn give(dir: &Path, value: Value) -> Value {
    let mut sys = Windows;
    let mut book = Ledger::open(&dir.join("ledger"), &sys).unwrap();
    let failures = book.edit(
        &mut sys,
        &[Edit::Apply {
            source: "wallpaper".into(),
            changes: vec![Change {
                target: Target::Desktop,
                value: value.clone(),
            }],
        }],
    );
    println!("failures: {failures:?}");
    assert!(failures.is_empty());
    let read = sys.read(&Target::Desktop).unwrap();
    println!("read back: {read:?}");
    read
}

#[test]
#[ignore = "changes the signed-in user's background: the lab VM only"]
fn vm_step() {
    assert_eq!(
        std::env::var("VANTA_VM").as_deref(),
        Ok("1"),
        "the lab VM only"
    );
    let step = std::env::var("VANTA_STEP").expect("VANTA_STEP");
    let dir = lab();
    let first = dir.join("first.json");
    if !first.exists() {
        let before = Windows.read(&Target::Desktop).unwrap();
        println!("before: {before:?}");
        std::fs::write(&first, serde_json::to_string(&before).unwrap()).unwrap();
    }
    println!("screens: {:?}", screens());
    match step.as_str() {
        "picture" => {
            let red = picture(&dir.join("red.png"), [200, 30, 40]);
            let want = on_every_screen(&red, Fit::Fill);
            assert_eq!(give(&dir, want.clone()), want);
        }
        "slideshow" => {
            let album = dir.join("album");
            picture(&album.join("1-green.png"), [30, 160, 70]);
            picture(&album.join("2-yellow.png"), [230, 200, 40]);
            let want = Value::Desktop {
                pictures: Vec::new(),
                fit: Fit::Fit.position(),
                slideshow: Some(Album {
                    folder: album.display().to_string(),
                    tick: 60_000,
                    shuffle: false,
                }),
                spotlight: false,
            };
            assert_eq!(give(&dir, want.clone()), want);
        }
        "picture-again" => {
            let blue = picture(&dir.join("blue.png"), [30, 60, 200]);
            let want = on_every_screen(&blue, Fit::Center);
            assert_eq!(give(&dir, want.clone()), want, "the slideshow ended");
        }
        "undo" => {
            let mut sys = Windows;
            let mut book = Ledger::open(&dir.join("ledger"), &sys).unwrap();
            let failures = book.edit(
                &mut sys,
                &[Edit::Undo {
                    source: "wallpaper".into(),
                }],
            );
            println!("failures: {failures:?}");
            assert!(failures.is_empty());
            let read = sys.read(&Target::Desktop).unwrap();
            println!("read back: {read:?}");
            let before: Value =
                serde_json::from_str(&std::fs::read_to_string(&first).unwrap()).unwrap();
            assert_eq!(read, before, "what Windows showed before");
            assert!(!book.has("wallpaper"));
        }
        "video" => {
            assert!(Path::new(WINDOWS_VIDEO).is_file(), "Windows' own video");
            video_settings(&dir, |s| {
                s.desktop.source = Some(Source::Video);
                s.desktop.video = Some(DesktopBackground {
                    path: WINDOWS_VIDEO.into(),
                    fit: Fit::Fill,
                    screens: Vec::new(),
                    view: None,
                    views: Vec::new(),
                });
                s.video_wallpaper_muted = true;
            });
        }
        "video-adjust" => video_settings(&dir, |s| {
            s.picture_dim = 0.4;
            s.desktop.blur = 12.0;
            s.desktop.tint = Some([0, 120, 255]);
            s.desktop.tint_amount = 0.4;
        }),
        "video-fit" => video_settings(&dir, |s| {
            if let Some(v) = s.desktop.video.as_mut() {
                v.fit = Fit::Fit;
            }
        }),
        "video-plain" => video_settings(&dir, |s| {
            s.picture_dim = 0.0;
            s.desktop.blur = 0.0;
            s.desktop.tint = None;
            if let Some(v) = s.desktop.video.as_mut() {
                v.fit = Fit::Fill;
            }
        }),
        "names-off" | "names-on" | "arrows-off" | "arrows-on" => {
            use vanta::home::clean_desktop::{make, Gave, ARROWS, NAMES};
            let exe = PathBuf::from(std::env::var("VANTA_EXE").expect("VANTA_EXE"));
            let data = dir.join("data");
            std::fs::create_dir_all(&data).unwrap();
            let on = step.ends_with("-on");
            let (what, target, source) = if step.starts_with("names") {
                (Gave::Names(on), Target::IconNames, NAMES)
            } else {
                (
                    Gave::Arrows(on),
                    vanta_core::ledger::migrate::shortcut_arrows(),
                    ARROWS,
                )
            };
            println!("before: {:?}", Windows.read(&target));
            let outcome = make(&exe, &data, what);
            let now = Windows.read(&target);
            let kept = Ledger::open(&data, &Windows).unwrap().has(source);
            println!("outcome: {outcome:?}; now: {now:?}; in the ledger: {kept}");
            match what {
                Gave::Names(on) => {
                    assert_eq!(outcome, None);
                    assert_eq!(now, Ok(Value::Flag { on }));
                }
                Gave::Arrows(on) => {
                    assert_eq!(outcome, Some(vanta::home::clean_desktop::Outcome::Explorer));
                    assert_eq!(now.as_ref().map(|v| *v == Value::Missing), Ok(on));
                }
                Gave::Icons(_) => unreachable!(),
            }
            // Off is recorded; on takes it back, so nothing is left.
            assert_eq!(kept, !on);
        }
        "explorer" => {
            let explorer = Path::new(&std::env::var_os("LOCALAPPDATA").unwrap())
                .join(r"Microsoft\Windows\Explorer\iconcache_idx.db");
            let before = std::fs::metadata(&explorer).and_then(|m| m.modified()).ok();
            vanta_core::tweaks::restart_explorer_afresh();
            let running = || {
                std::process::Command::new("tasklist")
                    .args(["/FI", "IMAGENAME eq explorer.exe", "/NH"])
                    .output()
                    .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("explorer.exe"))
            };
            let started = (0..40).any(|_| {
                std::thread::sleep(std::time::Duration::from_millis(500));
                running()
            });
            std::thread::sleep(std::time::Duration::from_secs(5));
            let after = std::fs::metadata(&explorer).and_then(|m| m.modified()).ok();
            println!("explorer: {started}; icon cache: {before:?} -> {after:?}");
            assert!(started);
            assert_ne!(before, after);
        }
        "pause" => pause(&dir),
        "quality" => quality(&dir),
        other => panic!("no step {other}"),
    }
}

/// The `quality` step (see the module).
fn quality(dir: &Path) {
    use std::time::{Duration, Instant};

    let data = dir.join("data");
    let sdr = dir.join("sdr.mp4");
    video::write_video(&sdr, (1280, 720), 30, 150, false);
    let full = dir.join("full.mp4");
    video::write_video(&full, (1920, 1080), 30, 150, false);
    let hdr = dir.join("hdr.mp4");
    video::write_video(&hdr, (1920, 1080), 30, 150, true);
    let own = vanta::video_facts::read(Path::new(WINDOWS_VIDEO)).expect("Windows' own video");
    println!("Windows' video: {own:?}");
    println!("the HDR video: {:?}", vanta::video_facts::read(&hdr));
    println!(
        "power-saving card: {:?}",
        vanta::video_facts::power_saving_name()
    );
    let choice = |path: &Path| DesktopBackground {
        path: path.display().to_string(),
        fit: Fit::Fill,
        screens: Vec::new(),
        view: None,
        views: Vec::new(),
    };
    video_settings(dir, |s| {
        s.desktop.source = Some(Source::Video);
        s.desktop.video = Some(choice(&sdr));
        s.video_wallpaper_muted = true;
        s.video_wallpaper_fps_cap = 0;
        s.desktop.quality = vanta_core::desktop::Quality::default();
        s.desktop.blur = 0.0;
        // Nothing pauses it while it is counted.
        s.desktop.pause = Some(vanta_core::desktop::Pause {
            busy: false,
            full_screen: false,
            game: false,
            battery: false,
            remote: false,
            screen_off: false,
            covered: false,
            ..vanta_core::desktop::Pause::default()
        });
    });
    let log = data.join("vanta-debug.log");
    let _ = std::fs::remove_file(&log);
    std::env::set_var("VANTA_DATA_DIR", &data);
    std::env::set_var("VANTA_VIDEO_HDR", "1");
    vanta::video_supervisor::follow(data.clone());
    let text = || std::fs::read_to_string(&log).unwrap_or_default();
    // The first line with `what` written after `from` (the log's length).
    let after = |from: usize, what: &str, secs: u64| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            let all = text();
            if let Some(line) = all
                .get(from..)
                .and_then(|new| new.lines().find(|l| l.contains(what)))
            {
                println!("{:.1} s: {line}", start.elapsed().as_secs_f64());
                return Some(line.to_owned());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        None
    };
    let rate = |line: String| -> f64 {
        line.split("vanta-video: ")
            .nth(1)
            .and_then(|r| r.split(' ').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(0.0)
    };
    // The script takes a picture while the step waits.
    let shot = |name: &str| {
        println!("shot: {name}");
        std::thread::sleep(Duration::from_secs(15));
    };

    // The frames drawn: the video's own, then at most 5.
    let first = after(0, "frames drawn a second", 60).expect("counted");
    let at_own = rate(first);
    assert!(at_own > 15.0, "about the video's own 30: {at_own}");
    let from = text().len();
    video_settings(dir, |s| s.video_wallpaper_fps_cap = 5);
    let capped = rate(after(from, "frames drawn a second", 30).expect("counted again"));
    assert!((4.0..=5.6).contains(&capped), "at most 5: {capped}");
    video_settings(dir, |s| s.video_wallpaper_fps_cap = 0);

    // Each screen's frames of a 1080p video, blurred: as large as the
    // screen, then 720 lines, scaled to the screen.
    let [left, top, right, bottom] = screens()[0].rect;
    let (w, h) = (right - left, bottom - top);
    let on = format!("on a {w}x{h} screen");
    let native = format!("frames {w}x{h} {on}");
    let lines = format!("frames {}x720 {on}", w * 720 / h);
    let from = text().len();
    video_settings(dir, |s| {
        s.desktop.video = Some(choice(&full));
        s.desktop.blur = 20.0;
    });
    after(from, &native, 30).expect("the screen's size");
    std::thread::sleep(Duration::from_secs(4));
    shot("blur-native");
    let from = text().len();
    video_settings(dir, |s| s.desktop.quality.lines = 720);
    after(from, &lines, 30).expect("720 lines");
    std::thread::sleep(Duration::from_secs(2));
    shot("blur-720");
    let from = text().len();
    video_settings(dir, |s| {
        s.desktop.quality.lines = 0;
        s.desktop.blur = 0.0;
    });
    after(from, &native, 30).expect("the screen's size");

    // The HDR video: in HDR frames, then (the switch off) mapped to SDR
    // by a player started again.
    let from = text().len();
    video_settings(dir, |s| s.desktop.video = Some(choice(&hdr)));
    after(from, "frames in HDR", 30).expect("HDR frames");
    after(from, &on, 30).expect("a window");
    assert!(
        !text()[from..].contains("can't") && !text()[from..].contains("couldn't"),
        "{}",
        text()
    );
    std::thread::sleep(Duration::from_secs(3));
    shot("hdr");
    let from = text().len();
    video_settings(dir, |s| s.desktop.quality.hdr = false);
    after(from, "started again for its new quality", 30).expect("started again");
    after(from, &on, 30).expect("a window");
    assert!(!text()[from..].contains("frames in HDR"), "{}", text());
    std::thread::sleep(Duration::from_secs(3));
    shot("sdr");
    println!("log:\n{}", text());
}

/// The `pause` step (see the module).
fn pause(dir: &Path) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    assert!(Path::new(WINDOWS_VIDEO).is_file(), "Windows' own video");
    let data = dir.join("data");
    video_settings(dir, |s| {
        s.desktop.source = Some(Source::Video);
        s.desktop.video = Some(DesktopBackground {
            path: WINDOWS_VIDEO.into(),
            fit: Fit::Fill,
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        });
        s.video_wallpaper_muted = true;
        s.desktop.pause = Some(vanta_core::desktop::Pause::default());
    });
    let log = data.join("vanta-debug.log");
    let _ = std::fs::remove_file(&log);
    std::env::set_var("VANTA_DATA_DIR", &data);
    // What the sensor bus reads, each second, as the supervisor's watch.
    let began = Instant::now();
    let readings = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counted = Arc::clone(&readings);
    // The player's own share of the processors, as the supervisor counts it.
    let player = || {
        std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq vanta-video.exe", "/FO", "CSV", "/NH"])
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .split(',')
                    .nth(1)
                    .and_then(|pid| pid.trim_matches('"').parse::<u32>().ok())
            })
    };
    let logical = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let last = std::sync::Mutex::new(None::<(u64, Instant)>);
    let _probe = vanta::sensors::watch_with(
        vanta::sensors::Needs {
            cpu: true,
            gpu: true,
            ..Default::default()
        },
        move |r| {
            counted.fetch_add(1, Ordering::Relaxed);
            let now = player()
                .and_then(vanta::sensors::cpu_time)
                .map(|t| (t, Instant::now()));
            let own = match (std::mem::replace(&mut *last.lock().unwrap(), now), now) {
                (Some((a, at)), Some((b, bt))) => Some(
                    100.0 * b.saturating_sub(a) as f64
                        / (bt.duration_since(at).as_nanos() as f64 / 100.0 * logical),
                ),
                _ => None,
            };
            println!(
                "reading at {:.1} s: processors {:?}, the player {own:?}, card {:?}",
                began.elapsed().as_secs_f64(),
                r.cpu,
                r.gpu.as_ref().map(|g| (g.load, g.engines.clone()))
            );
        },
    );
    vanta::video_supervisor::follow(data.clone());
    let lines = || std::fs::read_to_string(&log).unwrap_or_default();
    // Waits for `what` in the log; how long it took.
    let wait_for = |what: &str, secs: u64| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(secs) {
            if lines().contains(what) {
                return Some(start.elapsed());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    };
    let playing = || {
        std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq vanta-video.exe", "/NH"])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("vanta-video.exe"))
    };
    std::thread::sleep(Duration::from_secs(3));
    assert!(playing(), "the player runs");
    // The first readings can take a while on a fresh Windows.
    let start = Instant::now();
    while readings.load(Ordering::Relaxed) < 2 && start.elapsed() < Duration::from_secs(120) {
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("readings from {:.1} s", began.elapsed().as_secs_f64());
    // Its own load is left out: it plays on.
    assert_eq!(wait_for("paused", 12), None, "{}", lines());

    // Every processor busy, at the lowest level (see the module).
    video_settings(dir, |s| {
        s.desktop.pause = Some(vanta_core::desktop::Pause {
            above: vanta_core::desktop::PAUSE_LEAST,
            ..vanta_core::desktop::Pause::default()
        });
    });
    let stop = Arc::new(AtomicBool::new(false));
    let n = std::thread::available_parallelism().map_or(2, |n| n.get());
    let load: Vec<_> = (0..n)
        .map(|_| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let mut x = 0u64;
                while !stop.load(Ordering::Relaxed) {
                    x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
                }
            })
        })
        .collect();
    let paused = wait_for("video background: paused, the PC is busy", 20);
    let told = wait_for("vanta-video: paused, VANTA said so", 5);
    video_settings(dir, |s| {
        s.desktop.pause = Some(vanta_core::desktop::Pause::default());
    });
    stop.store(true, Ordering::Relaxed);
    let calm = Instant::now();
    for t in load {
        let _ = t.join();
    }
    println!("busy: paused after {paused:?}, the player told: {told:?}");
    assert!(paused.is_some() && told.is_some(), "{}", lines());
    let played = wait_for("video background: playing", 30).map(|_| calm.elapsed());
    let resumed = wait_for("vanta-video: playing", 5);
    println!("calm: playing after {played:?}, the player: {resumed:?}");
    assert!(played.is_some() && resumed.is_some(), "{}", lines());
    assert!(
        played.unwrap() >= Duration::from_secs(4),
        "5 s below the level first"
    );

    // The screens off (Windows' SC_MONITORPOWER), then woken by a key;
    // the busy switch off, so the video's own cost cannot pause it here.
    video_settings(dir, |s| {
        s.desktop.pause = Some(vanta_core::desktop::Pause {
            busy: false,
            ..vanta_core::desktop::Pause::default()
        });
    });
    std::thread::sleep(Duration::from_secs(2));
    let _ = std::fs::remove_file(&log);
    let off = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            "(Add-Type -Name P -Namespace V -PassThru -MemberDefinition \
             '[DllImport(\"user32.dll\")] public static extern bool PostMessage(System.IntPtr h, uint m, System.IntPtr w, System.IntPtr l);')\
             ::PostMessage([System.IntPtr]0xffff, 0x0112, [System.IntPtr]0xF170, [System.IntPtr]2)",
        ])
        .output()
        .unwrap();
    println!(
        "screens off: {}",
        String::from_utf8_lossy(&off.stdout).trim()
    );
    let dark = wait_for("video background: paused, the screens are off", 15);
    println!("screens: paused after {dark:?}; press a key to wake them");
    assert!(dark.is_some(), "{}", lines());
    let woken = wait_for("video background: playing", 90);
    println!("screens: playing after {woken:?}");
    assert!(woken.is_some(), "{}", lines());
    println!("log:\n{}", lines());
}
