//! The experimental Explorer styling tried in the lab VM (`00` §5, `01`
//! §9): a look each for the Start menu, quick settings, File Explorer and
//! Settings, a picture of each, Explorer and the three hosts still up a
//! minute later with the breaker untouched; then the styling off and
//! Windows' own looks back. It loads VANTA's engine into Explorer, so it
//! runs only where `VANTA_LAB_VM` is set: in the VM.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vanta::shell_hosts::{self, Host};
use vanta::shell_mods::{self, Mods};
use vanta_shell_engine::host;
use windows::Win32::Graphics::Gdi::{
    BitBlt, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC,
    SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, SRCCOPY,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_ESCAPE,
    VK_LWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

/// The whole screen as it shows, to `<dir>/<name>.bmp`.
fn shot(dir: &Path, name: &str) {
    // SAFETY: GDI objects are made, used and released here; the bits are
    // read while the section is alive.
    let image = unsafe {
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let section =
            CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).unwrap();
        let old = SelectObject(dc, section.into());
        BitBlt(
            dc,
            0,
            0,
            width,
            height,
            Some(screen),
            0,
            0,
            SRCCOPY | CAPTUREBLT,
        )
        .unwrap();
        let bgra =
            std::slice::from_raw_parts(bits.cast::<u8>(), (width * height * 4) as usize).to_vec();
        SelectObject(dc, old);
        let _ = DeleteObject(section.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        common::Image {
            width,
            height,
            bgra,
        }
    };
    std::fs::write(dir.join(format!("{name}.bmp")), image.bmp()).unwrap();
}

/// Keys pressed in order, then let go in reverse.
fn keys(vks: &[VIRTUAL_KEY]) {
    let key = |vk: VIRTUAL_KEY, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    Default::default()
                },
                ..Default::default()
            },
        },
    };
    let mut all: Vec<INPUT> = vks.iter().map(|&vk| key(vk, false)).collect();
    all.extend(vks.iter().rev().map(|&vk| key(vk, true)));
    // SAFETY: inputs made here, of the size given.
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

fn pause(secs: u64) {
    std::thread::sleep(Duration::from_secs(secs));
}

/// What the engine said matched nothing, as it wrote it.
fn unmatched() -> String {
    let key = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(vanta_shell_engine::KEY)
        .ok();
    key.and_then(|k| k.get_value::<String, _>("Unmatched").ok())
        .unwrap_or_default()
}

#[test]
#[ignore = "loads VANTA's engine into Explorer: the lab VM only"]
fn explorer_styling_in_the_lab_vm() {
    assert_eq!(
        std::env::var("VANTA_LAB_VM").as_deref(),
        Ok("1"),
        "only in the lab VM"
    );
    let data = std::env::temp_dir().join("vanta-explorer-trial");
    let _ = std::fs::remove_dir_all(&data);
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("VANTA_DATA_DIR", &data);
    let shots =
        PathBuf::from(std::env::var("VANTA_SHOTS").unwrap_or_else(|_| "C:\\dev\\shots".into()));
    std::fs::create_dir_all(&shots).unwrap();
    assert!(
        shell_mods::explorer_offered().is_ok(),
        "offered on this build"
    );
    let explorer = host::explorer_pid().expect("Explorer runs");
    shot(&shots, "0-before");

    // On, with a look each.
    let on = Mods {
        experimental: true,
        start_theme: "glass".into(),
        panel_theme: "glass".into(),
        files_theme: "seamless".into(),
        settings_theme: "midnight".into(),
        ..Mods::default()
    };
    let started = Instant::now();
    shell_mods::set_explorer(&on);
    pause(3);
    eprintln!(
        "engine in Explorer: {}",
        shell_mods::engine_in() == explorer
    );

    // Not waited for: the folder window can keep a process of its own
    // (the lab VM's second Explorer) after the trial.
    #[allow(clippy::zombie_processes)]
    let _folder = std::process::Command::new("explorer.exe")
        .arg("C:\\dev")
        .spawn()
        .unwrap();
    pause(8);
    shot(&shots, "1-files");

    // The Start menu: opened once for the engine to go in, then again.
    keys(&[VK_LWIN]);
    pause(4);
    keys(&[VK_ESCAPE]);
    pause(2);
    keys(&[VK_LWIN]);
    pause(4);
    shot(&shots, "2-start");
    keys(&[VK_ESCAPE]);
    pause(2);

    // Quick settings (Windows+A), twice for the same reason.
    keys(&[VK_LWIN, VIRTUAL_KEY(u16::from(b'A'))]);
    pause(4);
    keys(&[VK_ESCAPE]);
    pause(2);
    keys(&[VK_LWIN, VIRTUAL_KEY(u16::from(b'A'))]);
    pause(4);
    shot(&shots, "3-panel");
    keys(&[VK_ESCAPE]);
    pause(2);

    // Settings.
    std::process::Command::new("cmd")
        .args(["/c", "start", "ms-settings:"])
        .status()
        .unwrap();
    pause(10);
    shot(&shots, "4-settings");

    let mut missing = Vec::new();
    for (h, name) in [
        (Host::Start, "Start"),
        (Host::Panel, "quick settings"),
        (Host::Settings, "Settings"),
    ] {
        let in_it = shell_hosts::loaded_in(h) != 0;
        eprintln!("engine in {name}: {in_it}");
        if !in_it {
            missing.push(name);
        }
    }
    let explorer_has_it = shell_mods::engine_in() == explorer;
    // A minute and more with the engine in: nothing ended, nothing stopped.
    while started.elapsed() < Duration::from_secs(75) {
        pause(1);
    }
    assert_eq!(host::explorer_pid(), Some(explorer), "Explorer stayed up");
    assert!(!vanta::shell_guard::tripped(), "the breaker held");
    for h in [Host::Start, Host::Panel, Host::Settings] {
        assert!(!shell_hosts::stopped(h), "{h:?} kept the engine");
    }
    eprintln!("unmatched: {:?}", unmatched());
    for line in vanta_core::debug::last_lines(&data, 60) {
        eprintln!("log: {line}");
    }
    assert!(explorer_has_it, "the engine went into Explorer");
    assert!(
        missing.is_empty(),
        "the engine went into every host: not {missing:?}"
    );
    // Every value the hosts' rules ask for was made: a brush, a requested
    // theme (its words light on the dark looks while Windows is light).
    let notes = data
        .join("local")
        .join("shell-open")
        .join("log")
        .join("vanta-shell.log");
    let notes = std::fs::read_to_string(&notes).unwrap_or_default();
    let unmade: Vec<&str> = notes
        .lines()
        .filter(|l| {
            l.contains("styler: no ")
                || l.contains("styler: unknown type")
                || l.contains("is a brush, not")
        })
        .collect();
    assert!(unmade.is_empty(), "the engine made every value: {unmade:?}");
    eprintln!("hosts' notes: {} lines", notes.lines().count());

    // Off: Windows' own looks again.
    shell_mods::set_explorer(&Mods {
        experimental: false,
        ..on
    });
    pause(3);
    shot(&shots, "5-off-files-settings");
    keys(&[VK_LWIN]);
    pause(4);
    shot(&shots, "6-off-start");
    keys(&[VK_ESCAPE]);
    pause(2);
    shell_mods::leave_explorer();
    assert_eq!(host::explorer_pid(), Some(explorer), "Explorer still up");
    eprintln!("done in {} s", started.elapsed().as_secs());
}
