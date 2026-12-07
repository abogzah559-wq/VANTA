//! The shell engine in the Start menu's and the notification centre's own
//! processes (the taskbar's is Explorer, see `shell_mods`).
//!
//! Both run in app containers: they can't read VANTA's registry key or its
//! folders, so they get a copy of the engine in a folder they may read,
//! with their rules in a file beside it; the engine looks at that file a
//! few times a second.
//!
//! Each is watched on its own: when one of them ends within moments of
//! being given the engine, twice, it is left alone for the rest of this
//! run. (Windows starts such a process again by itself, so nothing is lost
//! but that look.)

use crate::lock_ext::LockSafe;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Host {
    /// The Start menu.
    Start,
    /// The notification centre and quick settings.
    Panel,
    /// The Settings app.
    Settings,
}

impl Host {
    /// The processes it may be, the likeliest first: newer builds of
    /// Windows 11 draw the panels in `ShellHost.exe`.
    fn exes(self) -> &'static [&'static str] {
        match self {
            Host::Start => &["StartMenuExperienceHost.exe"],
            Host::Panel => &["ShellHost.exe", "ShellExperienceHost.exe"],
            Host::Settings => &["SystemSettings.exe"],
        }
    }

    /// The engine reads its rules from this file beside itself.
    fn rules_file(self) -> &'static str {
        match self {
            Host::Start => "start-rules.txt",
            Host::Panel => "panel-rules.txt",
            Host::Settings => "settings-rules.txt",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

/// Ending this soon after the engine was loaded counts against it.
const SOON: Duration = Duration::from_secs(20);

/// This many times and the process is left alone.
const LIMIT: u32 = 2;

#[derive(Default)]
struct State {
    /// Whether rules are set (the engine is wanted there).
    wanted: bool,
    /// The process the engine is in (0: none), and since when.
    loaded_in: u32,
    loaded_at: Option<Instant>,
    strikes: u32,
    /// Kept open on the process the engine is in, to ask how it ended
    /// (0: none).
    handle: isize,
}

static STATES: Mutex<[State; 3]> = Mutex::new([
    State {
        wanted: false,
        loaded_in: 0,
        loaded_at: None,
        strikes: 0,
        handle: 0,
    },
    State {
        wanted: false,
        loaded_in: 0,
        loaded_at: None,
        strikes: 0,
        handle: 0,
    },
    State {
        wanted: false,
        loaded_in: 0,
        loaded_at: None,
        strikes: 0,
        handle: 0,
    },
]);

fn log(line: &str) {
    if let Some(dir) = crate::windows::aesthetics_page::data_dir() {
        tzt_core::debug::append_debug_log(&dir, &format!("shell add-ons: {line}"));
    }
}

/// The folder app containers may read: the engine's copy and the rules.
fn open_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join("VANTA")
            .join("shell-open");
        std::fs::create_dir_all(&dir).ok()?;
        // "All application packages" may read and run what is in it
        // (Windows' own tool for a folder's permissions).
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let ok = std::process::Command::new("icacls")
                .arg(&dir)
                .args(["/grant", "*S-1-15-2-1:(OI)(CI)(RX)"])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .is_ok_and(|o| o.status.success());
            if !ok {
                log("the engine's folder couldn't be opened to app containers");
                return None;
            }
            // Its notes (a log, for when a look doesn't show) go in a
            // folder of their own it may write to.
            let notes = dir.join("log");
            let _ = std::fs::create_dir_all(&notes);
            let _ = std::process::Command::new("icacls")
                .arg(&notes)
                .args(["/grant", "*S-1-15-2-1:(OI)(CI)(M)"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
        Some(dir)
    })
    .clone()
}

/// The engine's copy in [`open_dir`], named after its size and date so a
/// new build never overwrites one that is loaded.
fn engine_copy() -> Option<PathBuf> {
    let src = std::env::current_exe()
        .ok()?
        .with_file_name("vanta_shell.dll");
    let meta = std::fs::metadata(&src).ok()?;
    let stamp = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let dir = open_dir()?;
    let dst = dir.join(format!("vanta_shell-{}-{stamp}.dll", meta.len()));
    if !dst.exists() {
        std::fs::copy(&src, &dst).ok()?;
        crate::shell_mods::drop_old_copies(&dir, &dst);
    }
    Some(dst)
}

/// Gives `host` its rules (one per line; empty: none), and the engine if
/// it hasn't got it. Returns at once; the loading happens on a thread.
pub fn set_rules(host: Host, rules: &str) {
    if !crate::tweaks::is_windows_11() || crate::shell_guard::allowed().is_err() {
        return;
    }
    let wanted = !rules.trim().is_empty();
    {
        let mut states = STATES.lock_safe();
        let state = &mut states[host.index()];
        // Nothing was ever set and nothing is now: no folder, no file
        // (unless an earlier run left rules an engine may still be reading).
        if !wanted && !state.wanted && state.loaded_in == 0 && !left_over(host) {
            return;
        }
        state.wanted = wanted;
    }
    let Some(dir) = open_dir() else {
        return;
    };
    let _ = std::fs::write(dir.join(host.rules_file()), rules);
    if wanted {
        watch();
    }
}

/// Whether `host`'s rules file from an earlier run still has rules in it.
fn left_over(host: Host) -> bool {
    std::env::var_os("LOCALAPPDATA").is_some_and(|base| {
        let file = PathBuf::from(base)
            .join("VANTA")
            .join("shell-open")
            .join(host.rules_file());
        std::fs::metadata(file).is_ok_and(|m| m.len() > 0)
    })
}

/// Windows' own look back for both ("Reset everything", and on quitting:
/// the engine stays in the process but has no rules).
pub fn clear() {
    set_rules(Host::Start, "");
    set_rules(Host::Panel, "");
    set_rules(Host::Settings, "");
}

/// Whether `host` was left alone after ending with the engine twice.
pub fn stopped(host: Host) -> bool {
    STATES.lock_safe()[host.index()].strikes >= LIMIT
}

/// Whether the end of the process the engine was in counts against the
/// engine: it lived only `lived` with it. The Settings app is closed by
/// hand all the time, often moments after it was opened: there only a
/// crash counts.
fn counts_against(host: Host, crashed: bool, lived: Duration) -> bool {
    (host != Host::Settings || crashed) && lived < SOON
}

/// Whether the engine goes into process `now` (0: not running): it is
/// wanted, not there already, and the process was not left alone.
fn may_load(wanted: bool, now: u32, loaded_in: u32, strikes: u32) -> bool {
    wanted && now != 0 && loaded_in != now && strikes < LIMIT
}

/// One look at `host`: the engine goes into its process when it is wanted
/// and not there.
fn tend(host: Host) {
    #[cfg(windows)]
    {
        let (exe, now) = host
            .exes()
            .iter()
            .find_map(|exe| vanta_shell::host::pid_of(exe).map(|pid| (*exe, pid)))
            .unwrap_or((host.exes()[0], 0));
        {
            let mut states = STATES.lock_safe();
            let state = &mut states[host.index()];
            if state.loaded_in != 0 && state.loaded_in != now {
                // The process with the engine is gone.
                // The Settings app is closed by hand all the time, often
                // moments after it was opened: only a crash counts.
                let crashed = ended::crashed(std::mem::take(&mut state.handle));
                if state
                    .loaded_at
                    .is_some_and(|t| counts_against(host, crashed, t.elapsed()))
                {
                    state.strikes += 1;
                    log(&format!(
                        "{exe} ended soon after the engine was loaded ({} of {LIMIT})",
                        state.strikes
                    ));
                }
                state.loaded_in = 0;
            }
            if !may_load(state.wanted, now, state.loaded_in, state.strikes) {
                return;
            }
        }
        let Some(dll) = engine_copy() else {
            return;
        };
        crate::counters::count("engine: loaded into a program");
        match vanta_shell::host::inject_into(&dll, exe) {
            Ok(pid) => {
                let mut states = STATES.lock_safe();
                let state = &mut states[host.index()];
                state.loaded_in = pid;
                state.handle = ended::watch(pid);
                state.loaded_at = Some(Instant::now());
            }
            Err(e) => log(&format!("{exe}: {e}")),
        }
    }
    #[cfg(not(windows))]
    let _ = host;
}

/// The thread that looks at each of them, started once. It sleeps until
/// there is a reason to look: another window came to the front (Start, the
/// panel and Settings all do when opened), Explorer restarted, or a look
/// was just asked for. With a game in front it does nothing.
fn watch() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    static POKE: Mutex<Option<std::sync::mpsc::Sender<()>>> = Mutex::new(None);
    STARTED.call_once(|| {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        *POKE.lock_safe() = Some(tx.clone());
        {
            let tx = tx.clone();
            crate::hub::on_window_change(move || {
                let _ = tx.send(());
            });
        }
        crate::hub::on_news(move |n| {
            if *n == crate::hub::News::Taskbar {
                let _ = tx.send(());
            }
        });
        let _ = std::thread::Builder::new()
            .name("shell-hosts".into())
            .spawn(move || loop {
                if !crate::hub::front().game {
                    tend(Host::Start);
                    tend(Host::Panel);
                    tend(Host::Settings);
                }
                if rx.recv().is_err() {
                    return;
                }
                // The window is in front a moment before its process is
                // ready, and news comes in bursts: one look for all of it.
                std::thread::sleep(Duration::from_millis(500));
                while rx.try_recv().is_ok() {}
            });
    });
    if let Some(tx) = POKE.lock_safe().as_ref() {
        let _ = tx.send(());
    }
}

/// How a process ended: by itself (closed) or by a fault.
#[cfg(windows)]
#[allow(unsafe_code)]
mod ended {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    /// A handle kept on the process, to ask later how it ended (0: none).
    pub fn watch(pid: u32) -> isize {
        // SAFETY: the handle is closed in `crashed`.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .map_or(0, |h| h.0 as isize)
    }

    /// Whether the process behind `handle` ended with a fault (Windows'
    /// error codes for one start at 0xC0000000). Closes the handle.
    pub fn crashed(handle: isize) -> bool {
        if handle == 0 {
            return false;
        }
        let h = HANDLE(handle as *mut _);
        let mut code = 0u32;
        // SAFETY: a handle from `watch`, closed here once.
        unsafe {
            let ok = GetExitCodeProcess(h, &mut code).is_ok();
            let _ = CloseHandle(h);
            ok && is_fault(code)
        }
    }

    pub fn is_fault(code: u32) -> bool {
        (0xC000_0000..0xD000_0000).contains(&code)
    }
}

#[cfg(not(windows))]
mod ended {
    pub fn watch(_pid: u32) -> isize {
        0
    }
    pub fn crashed(_handle: isize) -> bool {
        false
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    const HOSTS: [Host; 3] = [Host::Start, Host::Panel, Host::Settings];

    #[test]
    fn every_process_the_engine_is_given_to_is_one_of_windows_own_shell_programs() {
        for host in HOSTS {
            for exe in host.exes() {
                let path = format!(r"C:\Windows\SystemApps\X\{exe}");
                assert!(
                    vanta_shell::is_shell_program(&path, r"C:\Windows"),
                    "{exe} would be refused by the engine"
                );
            }
        }
    }

    #[test]
    fn each_host_reads_its_own_rules_file() {
        let files: std::collections::HashSet<_> = HOSTS.iter().map(|h| h.rules_file()).collect();
        assert_eq!(files.len(), HOSTS.len());
        let slots: std::collections::HashSet<_> = HOSTS.iter().map(|h| h.index()).collect();
        assert_eq!(slots.len(), HOSTS.len());
    }

    #[test]
    fn an_early_end_counts_but_closing_settings_by_hand_does_not() {
        let soon = Duration::from_secs(3);
        let late = SOON + Duration::from_secs(1);
        assert!(counts_against(Host::Start, false, soon));
        assert!(counts_against(Host::Panel, true, soon));
        assert!(!counts_against(Host::Start, true, late));
        // Settings: closed by hand right away is nobody's fault.
        assert!(!counts_against(Host::Settings, false, soon));
        assert!(counts_against(Host::Settings, true, soon));
        assert!(!counts_against(Host::Settings, true, late));
    }

    #[test]
    fn the_engine_goes_in_once_and_never_after_two_strikes() {
        assert!(may_load(true, 500, 0, 0));
        // Not wanted, not running, already in that very process.
        assert!(!may_load(false, 500, 0, 0));
        assert!(!may_load(true, 0, 0, 0));
        assert!(!may_load(true, 500, 500, 0));
        // The process started again: once more, until it is left alone.
        assert!(may_load(true, 600, 500, 1));
        assert!(!may_load(true, 600, 500, LIMIT));
    }

    #[test]
    fn only_a_fault_counts_as_a_crash() {
        assert!(super::ended::is_fault(0xC000_0005));
        assert!(super::ended::is_fault(0xC000_0409));
        // Closed by hand, or ended from the task manager.
        assert!(!super::ended::is_fault(0));
        assert!(!super::ended::is_fault(1));
        assert!(!super::ended::is_fault(0xFFFF_FFFF));
    }
}
