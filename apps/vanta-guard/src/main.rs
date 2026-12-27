//! `vanta-guard.exe` (`01` §4, §10): watches `vanta.exe` while the app
//! holds state Windows must get back, gives it back within a second of
//! the app dying, and starts the app again once; a started-again app that
//! dies within a minute is left off, with a toast saying so. It also owns
//! the panic-restore hotkey, Ctrl+Alt+Shift+V: everything held is given
//! back and the app's windows hidden, even while the app's UI thread is
//! busy. A port of Muelle's `apps/dock/src/guard.rs` (MIT).
//!
//! The app starts it ([`vanta_core::guard::Link`]); its arguments and exit
//! codes are [`vanta_core::guard::Watch`] and [`vanta_core::guard::Outcome`].
#![windows_subsystem = "windows"]
#![allow(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == vanta_core::guard::APART) {
        std::process::exit(guard::apart(&args[1..]));
    }
    let outcome = match vanta_core::guard::Watch::parse(&args) {
        Some(watch) => guard::run(&watch),
        None => vanta_core::guard::Outcome::Arguments,
    };
    std::process::exit(outcome as i32);
}

#[cfg(windows)]
mod guard {
    use std::path::Path;
    use std::time::Duration;
    use vanta_core::guard::{self as link, win::Event, Held, Outcome, Watch};
    use vanta_shell::{taskband, taskbar};
    use windows::core::{BOOL, HSTRING};
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, GetProcessTimes, OpenProcess, INFINITE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    };
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, EnumWindows, GetSystemMetrics, GetWindowThreadProcessId,
        IsWindowVisible, MsgWaitForMultipleObjects, PeekMessageW, ShowWindowAsync, ASFW_ANY, MSG,
        PM_REMOVE, QS_ALLINPUT, SM_SHUTTINGDOWN, SW_HIDE, WM_HOTKEY,
    };
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    /// The panic-restore hotkey's id.
    const HOTKEY: i32 = 1;
    /// Ctrl+Alt+Shift+V (`01` §10), the one VANTA's shortcuts may not take.
    const KEY_V: u32 = vanta_core::shortcut::PANIC.vk;
    /// The hotkey may still be a guard's that is ending: tried again this
    /// often, this far apart.
    const HOTKEY_TRIES: u32 = 10;
    const HOTKEY_RETRY_MS: u32 = 100;

    /// The watched process, closed when dropped.
    struct Process(HANDLE);

    impl Drop for Process {
        fn drop(&mut self) {
            // SAFETY: the handle this value owns, closed once.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// Starts the guard as nobody's child (see `Link::start`): its process
    /// id, 0 when it did not start.
    pub fn apart(args: &[std::ffi::OsString]) -> i32 {
        let guard = std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).args(args).spawn());
        guard.map_or(0, |guard| guard.id().cast_signed())
    }

    /// Explorer may have ended with VANTA: its new taskbar is waited for
    /// this long, looked for this often.
    const EXPLORER: Duration = Duration::from_secs(10);
    const EXPLORER_STEP: Duration = Duration::from_millis(250);

    /// `give` once there is a taskbar to give back.
    fn with_taskbar(give: impl Fn() -> bool) -> bool {
        let start = std::time::Instant::now();
        while !taskbar::is_there() && start.elapsed() < EXPLORER {
            std::thread::sleep(EXPLORER_STEP);
        }
        give()
    }

    /// Windows' taskbar back as it was: apps' calls to their buttons
    /// (`04` S1.2) go to Explorer again, then the taskbar shows.
    fn give_taskbar_back(dir: &Path) -> bool {
        taskband::restore_after_exit();
        taskbar::give_back(dir)
    }

    /// What the shell held back as it was: Windows' taskbar, or every
    /// window's own transitions (`04` S1.9).
    fn give_shell_back(dir: &Path, held: &Held) -> bool {
        match held {
            Held::Taskbar => with_taskbar(|| give_taskbar_back(dir)),
            Held::AutoHide => with_taskbar(|| taskbar::slide_away(dir, false)),
            Held::Transitions => {
                vanta_shell::tracker::give_all_transitions_back();
                true
            }
            // Kept when VANTA ends; see `microphone_back` for the hotkey.
            Held::Microphone | Held::CursorClip { .. } => false,
        }
    }

    /// Watches the app until it ends, the app stops the guard or the
    /// hotkey is pressed.
    pub fn run(watch: &Watch) -> Outcome {
        let dir = watch.dir.as_path();
        let give_back = || link::give_back(dir, watch.pid, |h| give_shell_back(dir, h));
        let name = |what| link::event(watch.pid, watch.link, what);
        // SAFETY: plain values; the handle is closed by `Process`.
        let process = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                false,
                watch.pid,
            )
        }
        .map(Process);
        let (Ok(process), Ok(ready), Ok(panic), Ok(stop)) = (
            process,
            Event::open(&name(link::READY)),
            Event::open(&name(link::PANIC)),
            Event::open(&name(link::STOP)),
        ) else {
            let back = give_back();
            log(
                dir,
                &format!("guard: {} cannot be watched; gave back {back:?}", watch.pid),
            );
            return Outcome::Unwatched;
        };
        ready.set();
        let mut hotkey = register_hotkey();
        let mut tries = 1;
        loop {
            // The stop comes first: a guard told to stop never also acts
            // on the app's end.
            let handles = [stop.handle(), process.0];
            let wait = if hotkey || tries >= HOTKEY_TRIES {
                INFINITE
            } else {
                HOTKEY_RETRY_MS
            };
            // SAFETY: two live handles.
            let woke =
                unsafe { MsgWaitForMultipleObjects(Some(&handles), false, wait, QS_ALLINPUT) };
            match woke.0.wrapping_sub(WAIT_OBJECT_0.0) {
                0 => return Outcome::Stopped,
                1 => return ended(watch, dir, &process),
                2 => {
                    if hotkey_pressed() {
                        let microphone = link::held(dir, watch.pid).contains(&Held::Microphone);
                        let back = give_back();
                        hide_windows(watch.pid);
                        panic.set();
                        if microphone {
                            microphone_back(watch);
                        }
                        log(dir, &format!("guard: panic restore; gave back {back:?}"));
                        return Outcome::Panicked;
                    }
                }
                _ if wait != INFINITE => {
                    tries += 1;
                    hotkey = register_hotkey();
                    if !hotkey && tries == HOTKEY_TRIES {
                        log(dir, "guard: Ctrl+Alt+Shift+V belongs to another program");
                    }
                }
                _ => {
                    let back = give_back();
                    log(dir, &format!("guard: the wait failed; gave back {back:?}"));
                    return Outcome::Unwatched;
                }
            }
        }
    }

    /// The app ended: gives back what it held, then starts it again or
    /// leaves it off.
    fn ended(watch: &Watch, dir: &Path, process: &Process) -> Outcome {
        let back = link::give_back(dir, watch.pid, |h| give_shell_back(dir, h));
        let mut code = 0;
        // SAFETY: a live handle; a valid out slot.
        let _ = unsafe { GetExitCodeProcess(process.0, &mut code) };
        let ran = ran(process);
        // SAFETY: a plain query.
        let session_ending = unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0;
        let mut outcome = link::after_exit(code, watch.recovered, ran, session_ending);
        match outcome {
            Outcome::Restarted => {
                if let Err(e) = start(watch, link::RECOVERED) {
                    log(
                        dir,
                        &format!("guard: VANTA could not be started again: {e}"),
                    );
                    outcome = Outcome::StartFailed;
                }
            }
            Outcome::LeftOff => {
                if let Some((title, text)) = &watch.left_off {
                    if let Err(e) = toast(title, text) {
                        log(dir, &format!("guard: the toast failed: {e}"));
                    }
                }
            }
            _ => {}
        }
        log(
            dir,
            &format!(
                "guard: VANTA ended ({code:#x}) after {ran:?}; gave back {back:?}; {outcome:?}"
            ),
        );
        outcome
    }

    /// How long the ended process ran.
    fn ran(process: &Process) -> Duration {
        let (mut made, mut ended) = (FILETIME::default(), FILETIME::default());
        let (mut kernel, mut user) = (FILETIME::default(), FILETIME::default());
        // SAFETY: a live handle; valid out slots.
        let read =
            unsafe { GetProcessTimes(process.0, &mut made, &mut ended, &mut kernel, &mut user) };
        let ticks = |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
        match read {
            Ok(()) => Duration::from_nanos(ticks(ended).saturating_sub(ticks(made)) * 100),
            // Unknown: counted as long, so it is started again.
            Err(_) => link::LEFT_OFF_WITHIN,
        }
    }

    /// VANTA's effect leaves the microphone (`06` M7): that takes an
    /// administrator's yes, which a program of VANTA's own asks for.
    fn microphone_back(watch: &Watch) {
        // Windows asks in front of everything only for a program that may
        // come to the front: the hotkey gave that right to this one.
        // SAFETY: a plain call.
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        if let Err(e) = start(watch, link::MICROPHONE_BACK) {
            log(
                &watch.dir,
                &format!("guard: the microphone could not be given back: {e}"),
            );
        }
    }

    /// Starts VANTA with `what`.
    fn start(watch: &Watch, what: &str) -> std::io::Result<()> {
        let (program, args) = watch
            .start
            .split_first()
            .ok_or(std::io::ErrorKind::InvalidInput)?;
        std::process::Command::new(program)
            .args(args)
            .arg(what)
            .spawn()
            .map(drop)
    }

    fn register_hotkey() -> bool {
        // SAFETY: no window: WM_HOTKEY comes to this thread's queue.
        unsafe {
            RegisterHotKey(
                None,
                HOTKEY,
                MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                KEY_V,
            )
        }
        .is_ok()
    }

    /// Empties this thread's queue; whether the hotkey was in it.
    fn hotkey_pressed() -> bool {
        let mut msg = MSG::default();
        let mut pressed = false;
        // SAFETY: a valid out slot; this thread's queue (it has no windows).
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            pressed |= msg.message == WM_HOTKEY && msg.wParam.0 == HOTKEY as usize;
        }
        pressed
    }

    /// Hides every shown window of process `pid`. The hiding is queued to
    /// the windows' threads: a busy one hides them when it is free.
    fn hide_windows(pid: u32) {
        unsafe extern "system" fn each(hwnd: HWND, pid: LPARAM) -> BOOL {
            let mut owner = 0;
            // SAFETY: a window Windows passed; a valid out slot.
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut owner));
                if owner as isize == pid.0 && IsWindowVisible(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_HIDE);
                }
            }
            true.into()
        }
        // SAFETY: the callback above; the pid travels by value.
        let _ = unsafe { EnumWindows(Some(each), LPARAM(pid as isize)) };
    }

    /// A toast under VANTA's own app id, so Windows shows it as VANTA's.
    fn toast(title: &str, text: &str) -> windows::core::Result<()> {
        // SAFETY: plain values; "already initialised" is fine.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(title, text)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        toast.SetTag(&HSTRING::from(link::TOAST_TAG))?;
        toast.SetGroup(&HSTRING::from(link::TOAST_GROUP))?;
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(
            vanta_core::paths::APP_ID,
        ))?
        .Show(&toast)
    }

    fn toast_xml(title: &str, text: &str) -> String {
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
                .replace('\'', "&apos;")
        };
        format!(
            "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
            escape(title),
            escape(text)
        )
    }

    fn log(dir: &Path, line: &str) {
        vanta_core::debug::append_debug_log(dir, line);
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_toast_is_escaped() {
            assert_eq!(
                toast_xml("VANTA <off>", "a & 'b'"),
                "<toast><visual><binding template=\"ToastGeneric\"><text>VANTA &lt;off&gt;</text><text>a &amp; &apos;b&apos;</text></binding></visual></toast>"
            );
        }
    }
}
