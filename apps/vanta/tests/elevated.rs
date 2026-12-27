//! The elevated task for real (`03` F2.5): Windows' administrator prompt
//! is shown and answered. Only in the lab's VM, signed in as its
//! administrator without rights (UAC on), where the host answers the
//! prompt with the VM's keyboard: `VANTA_EXE` names the `vanta.exe` copied
//! there. Never on a real PC: they change the machine's settings.

#![cfg(windows)]
#![allow(unsafe_code)]

use std::path::PathBuf;
use std::time::{Duration, Instant};
use vanta::elevated::set_tweaks_with;
use vanta_core::ledger::windows::Windows;
use vanta_core::ledger::{self, Ledger, System, Target, Value};
use vanta_core::tweaks::{self, catalog};

/// A tweak of the machine's settings only, harmless and with no restart:
/// "Allow long paths" (`LongPathsEnabled`).
const TWEAK: &str = "long_paths_on";

fn exe() -> PathBuf {
    std::env::var_os("VANTA_EXE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_vanta")))
}

/// The tweak's one place, and what it holds now.
fn place() -> (Target, Value) {
    let t = catalog::find(TWEAK).unwrap();
    let target = ledger::tweak_target(&t, &t.ops[0]);
    let now = Windows.read(&target).unwrap();
    (target, now)
}

/// The ledger kept in `dir`.
fn ledger(dir: &std::path::Path) -> Ledger {
    Ledger::open(dir, &Windows).unwrap()
}

fn data(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-elevated-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// On through one prompt (accepted), recorded in the ledger with what it
/// found; off through another, back to that and the record gone.
#[test]
#[ignore = "shows Windows' administrator prompt: the lab VM only"]
fn a_machine_tweak_applies_through_one_prompt_and_is_recorded() {
    assert!(
        !vanta::elevation::is_elevated(),
        "run without administrator rights"
    );
    let dir = data("accepted");
    let t = catalog::find(TWEAK).unwrap();
    assert_eq!(tweaks::is_on(&t), Some(false), "a clean VM has it off");
    let (target, found) = place();
    eprintln!("STEP on: accept the prompt");
    let failed = set_tweaks_with(&exe(), &dir, &[(TWEAK.into(), true)]);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(tweaks::is_on(&t), Some(true));
    let entries = ledger(&dir).entries().to_vec();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].source, ledger::tweak_source(TWEAK));
    assert_eq!(entries[0].target, target);
    assert_eq!(entries[0].before, found);
    assert_eq!(entries[0].after, Value::dword(1));
    eprintln!(
        "LEDGER {}",
        std::fs::read_to_string(dir.join(ledger::FILE)).unwrap()
    );
    eprintln!("STEP off: accept the prompt");
    let failed = set_tweaks_with(&exe(), &dir, &[(TWEAK.into(), false)]);
    assert!(failed.is_empty(), "{failed:?}");
    assert_eq!(tweaks::is_on(&t), Some(false));
    assert_eq!(place().1, found);
    assert!(ledger(&dir).entries().is_empty());
}

/// Declined: nothing changes and nothing is recorded.
#[test]
#[ignore = "shows Windows' administrator prompt: the lab VM only"]
fn a_declined_prompt_changes_nothing() {
    let dir = data("declined");
    let (_, found) = place();
    eprintln!("STEP on: decline the prompt");
    let failed = set_tweaks_with(&exe(), &dir, &[(TWEAK.into(), true)]);
    assert_eq!(failed, vec![format!("{TWEAK}: declined")]);
    assert_eq!(place().1, found);
    assert!(ledger(&dir).entries().is_empty());
    assert_ne!(found, Value::dword(1));
}

/// The first shortcut in the Start menu of every user's.
fn shared_shortcut() -> Option<PathBuf> {
    let data = std::env::var_os("ProgramData")?;
    let mut dirs = vec![PathBuf::from(data).join(r"Microsoft\Windows\Start Menu\Programs")];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).ok()?.flatten() {
            let path = e.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("lnk"))
            {
                return Some(path);
            }
        }
    }
    None
}

/// `03` F4.4's done-when: changes of every kind the ledger records (a
/// machine tweak, a service, the user's values, the taskbar's auto-hide,
/// the wallpaper, 0.1.0's shortcut arrow and the icon of a shortcut of
/// every user's) made in one step through one prompt (accepted); "Reset
/// everything" through one more: every place holds what it held before,
/// and the ledger is empty.
#[test]
#[ignore = "shows Windows' administrator prompt: the lab VM only"]
fn a_reset_puts_back_every_recorded_value() {
    use vanta::elevated::{reset_with, AppSystem};
    use vanta_core::ledger::{Change, Edit};
    assert!(
        !vanta::elevation::is_elevated(),
        "run without administrator rights"
    );
    let dir = data("reset");
    let exe = exe();
    let one = |source: &str, target: Target, value: Value| Edit::Apply {
        source: source.into(),
        changes: vec![Change { target, value }],
    };
    let mut edits = Vec::new();
    for id in ["long_paths_on", "sysmain_off", "mouse_accel_off"] {
        let t = catalog::find(id).unwrap();
        edits.push(Edit::Apply {
            source: ledger::tweak_source(id),
            changes: ledger::tweak_changes(&t, true),
        });
    }
    let hidden = match Windows.read(&Target::TaskbarAutoHide).unwrap() {
        Value::Flag { on } => on,
        v => panic!("{v:?}"),
    };
    edits.push(one(
        "look:autoHide",
        Target::TaskbarAutoHide,
        Value::Flag { on: !hidden },
    ));
    let now = Windows.read(&Target::Wallpaper).unwrap();
    let picture = [
        r"C:\Windows\Web\Wallpaper\Windows\img19.jpg",
        r"C:\Windows\Web\Wallpaper\Windows\img0.jpg",
    ]
    .into_iter()
    .map(|p| Value::Path { path: p.into() })
    .find(|p| *p != now && matches!(p, Value::Path { path } if std::path::Path::new(path).exists()))
    .expect("one of Windows' own pictures");
    edits.push(one("wallpaper", Target::Wallpaper, picture));
    edits.push(one(
        "look:arrows",
        ledger::migrate::shortcut_arrows(),
        Value::sz(r"%SystemRoot%\System32\shell32.dll,-50"),
    ));
    let shortcut = shared_shortcut().expect("a shortcut in the shared Start menu");
    eprintln!("SHORTCUT {}", shortcut.display());
    edits.push(one(
        "app-icons",
        Target::ShortcutIcon { path: shortcut },
        Value::Icon {
            path: r"%SystemRoot%\System32\shell32.dll".into(),
            index: 3,
        },
    ));
    let targets: Vec<Target> = edits
        .iter()
        .flat_map(|e| match e {
            Edit::Apply { changes, .. } => changes.iter().map(|c| c.target.clone()).collect(),
            Edit::Undo { .. } => Vec::new(),
        })
        .collect();
    let before: Vec<Value> = targets.iter().map(|t| Windows.read(t).unwrap()).collect();
    for (t, b) in targets.iter().zip(&before) {
        eprintln!("BEFORE {t} = {b:?}");
    }

    eprintln!("STEP apply: accept the prompt");
    let mut kept = ledger(&dir);
    let failed = kept.edit(&mut AppSystem::new(&exe, &dir), &edits);
    assert!(failed.is_empty(), "{failed:?}");
    drop(kept);
    for (t, b) in targets.iter().zip(&before) {
        let now = Windows.read(t).unwrap();
        eprintln!("CHANGED {t} = {now:?}");
        assert_ne!(&now, b, "{t}");
    }
    assert_eq!(ledger(&dir).entries().len(), targets.len());

    eprintln!("STEP reset: accept the prompt");
    let failed = reset_with(&exe, &dir);
    assert!(failed.is_empty(), "{failed:?}");
    for (t, b) in targets.iter().zip(&before) {
        let now = Windows.read(t).unwrap();
        eprintln!("BACK {t} = {now:?}");
        assert_eq!(&now, b, "{t}");
    }
    assert!(ledger(&dir).entries().is_empty());
}

/// `07` P2: every tweak the Tweaks page offers on this Windows is turned
/// the other way through one prompt (on, or off for one that is on
/// already), reads back from Windows that way, and is turned back through
/// a second: every place it changed holds what it held before and the
/// ledger is empty. One that fails is named with why.
#[test]
#[ignore = "shows Windows' administrator prompt: the lab VM only"]
fn every_offered_tweak_goes_on_reads_back_and_comes_back() {
    assert!(
        !vanta::elevation::is_elevated(),
        "run without administrator rights"
    );
    let dir = data("every");
    let exe = exe();
    let offered: Vec<tweaks::Tweak> = catalog::all().into_iter().filter(|t| t.shows()).collect();
    let mut bad = Vec::new();
    let mut flips = Vec::new();
    // One whose state cannot be read is not offered on this PC (the page
    // leaves it out): named, not tried.
    for t in &offered {
        match tweaks::is_on(t) {
            Some(on) => flips.push((t.id.to_owned(), on)),
            None => eprintln!("NOT HERE {}: cannot be read on this PC", t.id),
        }
    }
    let places: Vec<(&str, Target)> = offered
        .iter()
        .flat_map(|t| {
            ledger::tweak_changes(t, true)
                .into_iter()
                .map(move |c| (t.id, c.target))
        })
        .collect();
    let before: Vec<Result<Value, String>> = places.iter().map(|(_, p)| Windows.read(p)).collect();
    eprintln!(
        "{} tweaks offered here, {} places",
        offered.len(),
        places.len()
    );

    eprintln!("STEP turn: accept the prompt");
    let turned: Vec<(String, bool)> = flips.iter().map(|(id, on)| (id.clone(), !on)).collect();
    let started = Instant::now();
    let failed = set_tweaks_with(&exe, &dir, &turned);
    eprintln!("turned in {:.1} s", started.elapsed().as_secs_f32());
    for f in &failed {
        bad.push(format!("turning: {f}"));
    }
    // Only what turned is turned back: one that did not was put back
    // already (the ledger reads every change back).
    let mut back = Vec::new();
    for (id, was) in &flips {
        let t = catalog::find(id).unwrap();
        let now = tweaks::is_on(&t);
        let ok = now == Some(!was);
        if ok {
            back.push((id.clone(), *was));
        }
        eprintln!(
            "{} {id}: was {}, reads {now:?}",
            if ok { "OK  " } else { "BAD " },
            if *was { "on" } else { "off" }
        );
        if !ok && !failed.iter().any(|f| f.starts_with(&format!("{id}:"))) {
            bad.push(format!("{id}: reads {now:?} after turning"));
        }
    }

    eprintln!("STEP back: accept the prompt");
    let started = Instant::now();
    for f in set_tweaks_with(&exe, &dir, &back) {
        bad.push(format!("back: {f}"));
    }
    eprintln!("back in {:.1} s", started.elapsed().as_secs_f32());
    for ((id, place), was) in places.iter().zip(&before) {
        let now = Windows.read(place);
        if now != *was {
            bad.push(format!("{id}: {place} reads {now:?}, held {was:?}"));
        }
    }
    let left: Vec<String> = ledger(&dir)
        .entries()
        .iter()
        .map(|e| format!("{} {}", e.source, e.target))
        .collect();
    if !left.is_empty() {
        bad.push(format!("left in the ledger: {}", left.join(", ")));
    }
    for b in &bad {
        eprintln!("FAILED {b}");
    }
    assert!(bad.is_empty(), "{} failed", bad.len());
}

/// The app started as administrator starts itself again without, and
/// the elevated copy ends.
#[test]
#[ignore = "shows Windows' administrator prompt: the lab VM only"]
fn the_app_started_as_administrator_runs_without() {
    use windows::core::{w, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::WaitForSingleObject;
    use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
    assert!(!vanta::elevation::is_elevated());
    let exe = HSTRING::from(exe().as_os_str());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    eprintln!("STEP app: accept the prompt");
    // SAFETY: the strings outlive the call; the handle is closed below.
    unsafe { ShellExecuteExW(&mut info) }.expect("the prompt accepted");
    // SAFETY: the elevated copy's handle: it ends on its own.
    let ended = unsafe { WaitForSingleObject(info.hProcess, 20_000) } == WAIT_OBJECT_0;
    // SAFETY: the same handle, closed once.
    let elevated_pid = unsafe {
        let pid = windows::Win32::System::Threading::GetProcessId(info.hProcess);
        let _ = CloseHandle(info.hProcess);
        pid
    };
    assert!(ended, "the elevated copy ended");
    // The copy without rights shows its tray icon's window.
    let start = Instant::now();
    let pid = loop {
        // SAFETY: plain queries.
        let found = unsafe {
            FindWindowW(w!("VANTA.Tray"), w!("VANTA")).ok().map(|h| {
                let mut owner = 0;
                GetWindowThreadProcessId(h, Some(&mut owner));
                owner
            })
        };
        if let Some(p) = found.filter(|&p| p != 0 && p != elevated_pid) {
            break p;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no app started");
        std::thread::sleep(Duration::from_millis(100));
    };
    let elevated = token_elevated(pid);
    eprintln!("APP pid {pid} elevated {elevated:?}");
    stop(pid);
    assert_eq!(elevated, Some(false));
}

/// Whether process `pid` runs elevated (none: it could not be asked,
/// which for a process without rights asking an elevated one is so).
fn token_elevated(pid: u32) -> Option<bool> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: handles opened here and closed here.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened.ok()?;
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut e as *mut _ as *mut _),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        let _ = CloseHandle(token);
        read.ok()?;
        Some(e.TokenIsElevated != 0)
    }
}

fn stop(pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    // SAFETY: the test's own app, ended.
    unsafe {
        if let Ok(p) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(p, 0);
            let _ = CloseHandle(p);
        }
    }
}
