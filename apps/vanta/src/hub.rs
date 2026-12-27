//! What Windows announces, heard in one place: one thread with one hidden
//! window sleeps until Windows has something to say, and tells whoever
//! asked. Nothing here looks on a timer.
//!
//! It knows whether a game is in front: Windows says when another window
//! comes to the front (a WinEvent, delivered here, with nothing loaded into
//! any other program) and when a window takes or leaves the whole screen
//! (the notice app bars get). It also passes on the two broadcasts every
//! top-level window gets: a setting of Windows changed, and the taskbar was
//! made again (Explorer restarted).

#![allow(unsafe_code)]

use crate::lock_ext::LockSafe;
use std::sync::{Arc, Mutex};
use vanta_core::settings::Settings;

/// The program in front.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
    /// It is a game: a program filling the screen (not a browser or a
    /// video player), or one that has a game profile.
    pub game: bool,
    /// Its process; 0: none, or VANTA itself.
    pub pid: u32,
    /// Its file name, lower case.
    pub exe: String,
    /// Its window; of a dialog, the window it belongs to.
    pub window: isize,
    /// One of VANTA's own windows is in front.
    pub ours: bool,
}

/// Programs that fill the screen without being games: browsers and video
/// players (a film watched full screen is not a game to capture).
const NOT_GAMES: [&str; 22] = [
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "opera_gx.exe",
    "vivaldi.exe",
    "arc.exe",
    "zen.exe",
    "vlc.exe",
    "mpc-hc64.exe",
    "mpc-hc.exe",
    "mpc-be64.exe",
    "mpv.exe",
    "potplayermini64.exe",
    "wmplayer.exe",
    "video.ui.exe",
    "microsoft.media.player.exe",
    "applicationframehost.exe",
    "powerpnt.exe",
    "explorer.exe",
    "mstsc.exe",
];

/// Whether a program (its file name, lower case) is one of those.
pub fn is_never_a_game(exe: &str) -> bool {
    NOT_GAMES.contains(&exe)
}

/// Whether the program in front counts as a game.
pub fn is_game(exe: &str, fills_the_screen: bool, has_profile: bool) -> bool {
    has_profile || (fills_the_screen && !is_never_a_game(exe))
}

/// A broadcast from Windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// A setting of Windows changed: the number Windows gave it (0 when it
    /// has none) and its name ("ImmersiveColorSet" for light / dark and the
    /// accent; empty when Windows gave none).
    Setting { code: u32, name: String },
    /// The taskbar was made again: Explorer restarted.
    Taskbar,
}

type Listener = Box<dyn Fn(&Front) + Send + Sync>;
type NewsListener = Box<dyn Fn(&News) + Send + Sync>;

static NEWS: Mutex<Vec<NewsListener>> = Mutex::new(Vec::new());

/// Has `f` called, on the hub's thread, for each broadcast from Windows.
/// It should only pass the news on.
pub fn on_news(f: impl Fn(&News) + Send + Sync + 'static) {
    NEWS.lock_safe().push(Box::new(f));
}

type Plain = Box<dyn Fn() + Send + Sync>;
static MOVES: Mutex<Vec<Plain>> = Mutex::new(Vec::new());

/// Has `f` called, on the hub's thread, each time the windows on screen
/// change: one is made or closed, comes to the front, is made small or
/// large, or takes or leaves the whole screen (game or not).
/// It should only pass the news on.
pub fn on_window_change(f: impl Fn() + Send + Sync + 'static) {
    MOVES.lock_safe().push(Box::new(f));
}

/// Runs one listener. Windows calls the hub from its own code, where a
/// panic would end VANTA: a listener that fails is skipped, and the rest
/// still hear the news.
fn tell(f: impl FnOnce()) {
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {}
}

/// Has the hub also say when the window in front is made large or goes
/// back to its own size (asked for only by what needs it: it is heard
/// from that one window, and never from a game).
pub fn follow_front_size(on: bool) {
    #[cfg(windows)]
    win::follow_front_size(on);
    #[cfg(not(windows))]
    let _ = on;
}

/// The same for these windows, wherever they are (none: an empty list).
pub fn follow_sizes_of(windows: Vec<isize>) {
    #[cfg(windows)]
    win::follow_sizes_of(windows);
    #[cfg(not(windows))]
    let _ = windows;
}

fn window_changed() {
    for f in MOVES.lock_safe().iter() {
        tell(f);
    }
}

/// Whether a notice from the shell is news: a window made (1), closed (2),
/// brought forward (4) or made small or large (5), and not one of VANTA's
/// own. A title redrawn (6), a flashing button and the rest are not.
pub fn shell_notice_is_news(kind: u32, ours: bool) -> bool {
    matches!(kind, 1 | 2 | 4 | 5) && !ours
}

fn announce(news: &News) {
    for f in NEWS.lock_safe().iter() {
        tell(|| f(news));
    }
}

/// Has `f` called once, when the process ends (at once when it is not
/// there, or cannot be waited on). A thread of its own sleeps on the
/// process until then.
pub fn when_gone(pid: u32, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name("when-gone".into())
        .spawn(move || {
            let _ = wait_for_the_end_of(pid);
            f();
        });
}

/// Sleeps until the process has ended. False when it runs and may not be
/// waited on (a protected game's).
pub fn wait_for_the_end_of(pid: u32) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED};
        use windows::Win32::System::Threading::{
            OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
        };
        // SAFETY: a handle opened here, waited on and closed.
        unsafe {
            match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                Ok(h) => {
                    WaitForSingleObject(h, INFINITE);
                    let _ = CloseHandle(h);
                    true
                }
                Err(e) => e.code() != E_ACCESSDENIED,
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        true
    }
}

static FRONT: Mutex<Option<Front>> = Mutex::new(None);
static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

/// What is in front now, as last heard.
pub fn front() -> Front {
    FRONT.lock_safe().clone().unwrap_or_default()
}

/// Has `f` called, on the hub's thread, each time something else comes to
/// the front. It should only pass the news on.
pub fn on_front(f: impl Fn(&Front) + Send + Sync + 'static) {
    LISTENERS.lock_safe().push(Box::new(f));
}

fn publish(now: Front) {
    {
        let mut front = FRONT.lock_safe();
        if front.as_ref() == Some(&now) {
            return;
        }
        *front = Some(now.clone());
    }
    for f in LISTENERS.lock_safe().iter() {
        tell(|| f(&now));
    }
}

/// Starts the hub's thread, once a run.
pub fn start(settings: Arc<Mutex<Settings>>) {
    static STARTED: std::sync::Once = std::sync::Once::new();
    let mut first = false;
    STARTED.call_once(|| first = true);
    if !first {
        return;
    }
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new()
            .name("hub".into())
            .spawn(move || win::run(settings));
    }
    #[cfg(not(windows))]
    let _ = settings;
}

/// [`start`] with the settings as saved: the first thing that needs the
/// hub starts it.
pub fn start_saved() {
    let settings = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default();
    start(Arc::new(Mutex::new(settings)));
}

#[cfg(windows)]
mod win {
    use super::{announce, is_game, publish, Front, News};
    use crate::lock_ext::LockSafe;
    use std::sync::{Arc, Mutex, OnceLock};
    use vanta_core::settings::Settings;
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_NEW, ABN_FULLSCREENAPP, APPBARDATA};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetAncestor, GetForegroundWindow,
        GetMessageW, GetWindowThreadProcessId, IsZoomed, KillTimer, PostMessageW, RegisterClassW,
        RegisterShellHookWindow, RegisterWindowMessageW, SetTimer, EVENT_OBJECT_LOCATIONCHANGE,
        EVENT_SYSTEM_FOREGROUND, GA_ROOTOWNER, MSG, WINEVENT_OUTOFCONTEXT, WM_APP,
        WM_SETTINGCHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    /// The app bar notice's message.
    const APPBAR: u32 = WM_APP + 1;
    /// The one timer: a second look a moment after a window came to the
    /// front (a game often takes the whole screen just after).
    const LOOK_AGAIN: usize = 1;

    static SETTINGS: OnceLock<Arc<Mutex<Settings>>> = OnceLock::new();
    static WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    /// The number Windows gave the shell's notices (a window made, closed,
    /// brought forward, made small or large).
    static SHELL_NOTICE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    /// The number Windows gave the "taskbar made again" broadcast.
    static TASKBAR_MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    /// Asks the hub's thread to listen again for the sizes it follows.
    const SIZE_AGAIN: u32 = WM_APP + 2;
    /// Somebody wants to hear when the window in front is made large or
    /// goes back to its size (Windows gives no notice of its own for that).
    static FOLLOW_SIZE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    /// Other windows to hear the same of (the ones filling a screen now).
    static FOLLOW_TOO: Mutex<Vec<isize>> = Mutex::new(Vec::new());
    /// The window in front, when it is to be listened to (0: not).
    static FRONT_WINDOW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
    /// The windows listened to: the window, its listener, whether it was
    /// large when last seen. Only the hub's thread changes the list.
    static SIZES: Mutex<Vec<(isize, isize, bool)>> = Mutex::new(Vec::new());

    fn ask_again() {
        let hwnd = window();
        if !hwnd.is_invalid() {
            // SAFETY: a message posted to the hub's own window.
            unsafe {
                let _ = PostMessageW(Some(hwnd), SIZE_AGAIN, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn follow_front_size(on: bool) {
        if FOLLOW_SIZE.swap(on, std::sync::atomic::Ordering::Relaxed) != on {
            ask_again();
        }
    }

    pub fn follow_sizes_of(windows: Vec<isize>) {
        let mut too = FOLLOW_TOO.lock_safe();
        if *too != windows {
            *too = windows;
            drop(too);
            ask_again();
        }
    }

    /// Listens to the window in front (while that is asked for and it is
    /// not a game) and to the windows named, each on its own thread only:
    /// nothing is heard from the rest of the PC, nor from a game.
    fn listen_for_sizes() {
        let mut want: Vec<isize> = FOLLOW_TOO.lock_safe().clone();
        let front = FRONT_WINDOW.load(std::sync::atomic::Ordering::Relaxed);
        if front != 0 && !want.contains(&front) {
            want.push(front);
        }
        let mut sizes = SIZES.lock_safe();
        // SAFETY: hooks this thread made are taken away; the new ones are
        // out of context (nothing is loaded into the other program) and
        // each hears one thread of one program.
        unsafe {
            sizes.retain(|(w, hook, _)| {
                let keep = want.contains(w);
                if !keep {
                    let _ = UnhookWinEvent(HWINEVENTHOOK(*hook as *mut _));
                }
                keep
            });
            for w in want {
                if sizes.iter().any(|(have, ..)| *have == w) {
                    continue;
                }
                let hwnd = HWND(w as *mut _);
                let mut pid = 0u32;
                let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
                if thread == 0 || pid == 0 || pid == GetCurrentProcessId() {
                    continue;
                }
                let hook = SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(on_size),
                    pid,
                    thread,
                    WINEVENT_OUTOFCONTEXT,
                );
                if !hook.is_invalid() {
                    sizes.push((w, hook.0 as isize, IsZoomed(hwnd).as_bool()));
                }
            }
        }
    }

    unsafe extern "system" fn on_size(
        _hook: HWINEVENTHOOK,
        _event: u32,
        hwnd: HWND,
        object: i32,
        child: i32,
        _thread: u32,
        _time: u32,
    ) {
        // The window itself, not its parts or the pointer.
        if object != 0 || child != 0 {
            return;
        }
        let changed = {
            let mut sizes = SIZES.lock_safe();
            let Some(seen) = sizes.iter_mut().find(|(w, ..)| *w == hwnd.0 as isize) else {
                return;
            };
            // SAFETY: a plain question about a window (gone: not large).
            let large = unsafe { IsZoomed(hwnd) }.as_bool();
            // Moved or sized without becoming large or leaving it: not news.
            std::mem::replace(&mut seen.2, large) != large
        };
        if changed {
            super::window_changed();
        }
    }
    /// The name that came with a changed setting (none: empty).
    fn setting_name(lp: LPARAM) -> String {
        if lp.0 == 0 {
            return String::new();
        }
        // SAFETY: with this message Windows passes a NUL-terminated string
        // (copied into this process) or null, checked above; the read stops
        // at the NUL or at 128 characters.
        unsafe {
            let p = lp.0 as *const u16;
            let len = (0..128).take_while(|&i| *p.add(i) != 0).count();
            String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
        }
    }

    /// The file name (lower case) of a process.
    fn exe_of(pid: u32) -> String {
        // SAFETY: a handle opened here, read once and closed; the buffer is
        // of the length passed.
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return String::new();
            };
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(process);
            if !ok {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            vanta_core::game_profiles::exe_name(&path)
        }
    }

    /// Looks at the window in front and passes on what changed.
    fn look() {
        super::window_changed();
        // SAFETY: no arguments; a null window is checked.
        let hwnd = unsafe { GetForegroundWindow() };
        let mut pid = 0u32;
        if !hwnd.is_invalid() {
            // SAFETY: a window from the system and a valid out-pointer.
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        }
        // SAFETY: no arguments.
        if pid == 0 || pid == unsafe { GetCurrentProcessId() } {
            FRONT_WINDOW.store(0, std::sync::atomic::Ordering::Relaxed);
            listen_for_sizes();
            publish(Front {
                ours: pid != 0,
                ..Front::default()
            });
            return;
        }
        let exe = exe_of(pid);
        let fills = crate::game_window::foreground_is_fullscreen();
        let profile = !exe.is_empty()
            && SETTINGS
                .get()
                .is_some_and(|s| s.lock_safe().game_profiles.iter().any(|g| g.exe == exe));
        let game = is_game(&exe, fills, profile);
        // A Store app's window is a frame of Windows' own: the app is in it.
        let (pid, exe) = if exe == "applicationframehost.exe" {
            let inside = vanta_capture::win::process_of(hwnd.0 as isize).unwrap_or(pid);
            (inside, exe_of(inside))
        } else {
            (pid, exe)
        };
        let follow = FOLLOW_SIZE.load(std::sync::atomic::Ordering::Relaxed) && !game;
        FRONT_WINDOW.store(
            if follow { hwnd.0 as isize } else { 0 },
            std::sync::atomic::Ordering::Relaxed,
        );
        listen_for_sizes();
        // SAFETY: a plain question about a window (gone: none is given).
        let owner = unsafe { GetAncestor(hwnd, GA_ROOTOWNER) };
        let window = if owner.is_invalid() { hwnd } else { owner };
        publish(Front {
            game,
            pid,
            exe,
            window: window.0 as isize,
            ours: false,
        });
    }

    fn window() -> HWND {
        HWND(WINDOW.load(std::sync::atomic::Ordering::Relaxed) as *mut _)
    }

    unsafe extern "system" fn on_foreground(
        _hook: HWINEVENTHOOK,
        _event: u32,
        _hwnd: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        look();
        // SAFETY: our own window; setting the same timer again restarts it.
        unsafe {
            SetTimer(Some(window()), LOOK_AGAIN, 1500, None);
        }
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            APPBAR if wp.0 as u32 == ABN_FULLSCREENAPP => {
                look();
                LRESULT(0)
            }
            WM_SETTINGCHANGE => {
                announce(&News::Setting {
                    code: wp.0 as u32,
                    name: setting_name(lp),
                });
                LRESULT(0)
            }
            m if m != 0 && m == SHELL_NOTICE.load(std::sync::atomic::Ordering::Relaxed) => {
                // Only a window made, closed, brought forward, or made
                // small or large is news; a title redrawn or a button
                // flashing is not. VANTA's own windows are never news (or
                // each of its frames would wake it for another).
                let kind = wp.0 as u32 & 0x7fff;
                let about_a_window = matches!(kind, 1 | 2 | 4);
                let ours = about_a_window && {
                    let mut pid = 0u32;
                    // SAFETY: for these notices the value is a window (it
                    // may be gone: then no process is given); a valid
                    // out-pointer.
                    unsafe {
                        GetWindowThreadProcessId(HWND(lp.0 as *mut _), Some(&mut pid));
                        pid == GetCurrentProcessId()
                    }
                };
                if super::shell_notice_is_news(kind, ours) {
                    super::window_changed();
                }
                LRESULT(0)
            }
            m if m != 0 && m == TASKBAR_MADE.load(std::sync::atomic::Ordering::Relaxed) => {
                // The one asked for them before is gone with its Explorer.
                full_screens(hwnd);
                announce(&News::Taskbar);
                LRESULT(0)
            }
            SIZE_AGAIN => {
                look();
                LRESULT(0)
            }
            WM_TIMER if wp.0 == LOOK_AGAIN => {
                // SAFETY: our own window and timer.
                unsafe {
                    let _ = KillTimer(Some(hwnd), LOOK_AGAIN);
                }
                look();
                LRESULT(0)
            }
            // SAFETY: the default handling of a message for our window.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    /// Asks the taskbar to tell `hwnd` when a program takes or leaves the
    /// whole screen.
    fn full_screens(hwnd: HWND) {
        let mut bar = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            hWnd: hwnd,
            uCallbackMessage: APPBAR,
            ..Default::default()
        };
        // SAFETY: our own window; a structure of ours, of the size it says.
        unsafe { SHAppBarMessage(ABM_NEW, &mut bar) };
    }

    pub fn run(settings: Arc<Mutex<Settings>>) {
        let _ = SETTINGS.set(settings);
        // SAFETY: a window class and a hidden window of this thread, an
        // app bar registered for its notices only (it takes no space: no
        // position is ever set), an out-of-context WinEvent hook (nothing
        // is loaded into other programs), and this thread's message loop.
        unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return;
            };
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("VantaHub"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let Ok(hwnd) = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("VantaHub"),
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            ) else {
                return;
            };
            WINDOW.store(hwnd.0 as isize, std::sync::atomic::Ordering::Relaxed);
            TASKBAR_MADE.store(
                RegisterWindowMessageW(w!("TaskbarCreated")),
                std::sync::atomic::Ordering::Relaxed,
            );
            // The shell's notices come to this window as messages: nothing
            // is loaded into any program for them.
            SHELL_NOTICE.store(
                RegisterWindowMessageW(w!("SHELLHOOK")),
                std::sync::atomic::Ordering::Relaxed,
            );
            let _ = RegisterShellHookWindow(hwnd);
            full_screens(hwnd);
            let _hook = SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            );
            look();
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_filling_the_screen_is_a_game_unless_it_is_a_browser_or_player() {
        assert!(is_game("eldenring.exe", true, false));
        assert!(!is_game("eldenring.exe", false, false));
        assert!(!is_game("chrome.exe", true, false));
        assert!(!is_game("vlc.exe", true, false));
        // A program that will not give its name (a protected game) counts.
        assert!(is_game("", true, false));
    }

    #[test]
    fn only_other_programs_windows_coming_and_going_are_news() {
        for kind in [1, 2, 4, 5] {
            assert!(shell_notice_is_news(kind, false), "{kind}");
        }
        // VANTA's own windows: or each frame it draws would wake it again.
        assert!(!shell_notice_is_news(1, true));
        assert!(!shell_notice_is_news(4, true));
        // A title redrawn, a flashing taskbar button.
        assert!(!shell_notice_is_news(6, false));
        assert!(!shell_notice_is_news(0x8006 & 0x7fff, false));
    }

    #[test]
    fn a_program_with_a_game_profile_is_a_game_in_a_window_too() {
        assert!(is_game("factorio.exe", false, true));
        assert!(is_game("chrome.exe", true, true));
    }
}
