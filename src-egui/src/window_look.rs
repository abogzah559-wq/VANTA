//! How every app's window looks on Windows 11: its corners, the line round
//! it, and what its title bar is made of. Windows lets these be set on a
//! window from outside, so nothing is loaded into any app.
//!
//! They belong to each window and go when it closes, so they show only
//! while VANTA runs: its thread dresses the windows that are open and each
//! new one. Quitting, or "Reset everything", gives every open window
//! Windows' own look back.

#![allow(unsafe_code)]

use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Corners {
    /// As Windows draws them.
    #[default]
    Windows,
    Small,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Border {
    #[default]
    Windows,
    Hidden,
    /// Windows' accent colour.
    Accent,
    /// [`Saved::border_colour`].
    Colour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TitleBar {
    #[default]
    Windows,
    /// The darker Mica of tabbed apps.
    DeepMica,
    /// Frosted and see-through.
    Acrylic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub corners: Corners,
    pub border: Border,
    pub border_colour: [u8; 3],
    pub title_bar: TitleBar,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            corners: Corners::Windows,
            border: Border::Windows,
            border_colour: [124, 108, 255],
            title_bar: TitleBar::Windows,
        }
    }
}

impl Saved {
    /// Whether anything is changed from Windows' own look.
    pub fn any(&self) -> bool {
        self.corners != Corners::Windows
            || self.border != Border::Windows
            || self.title_bar != TitleBar::Windows
    }
}

/// Title-bar materials need Windows 11 22H2.
pub fn title_bars_here() -> bool {
    crate::tweaks::windows_build() >= 22621
}

/// What Windows is told for a window: the corner preference, the border
/// colour (0x00BBGGRR, or its two special values) and the backdrop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dress {
    corners: u32,
    border: u32,
    backdrop: u32,
}

const BORDER_DEFAULT: u32 = 0xFFFF_FFFF;
const BORDER_NONE: u32 = 0xFFFF_FFFE;

/// Windows' own look.
const PLAIN: Dress = Dress {
    corners: 0,
    border: BORDER_DEFAULT,
    backdrop: 0,
};

fn colour_ref([r, g, b]: [u8; 3]) -> u32 {
    u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
}

fn dress(look: &Saved, accent: [u8; 3]) -> Dress {
    Dress {
        corners: match look.corners {
            Corners::Windows => 0,
            Corners::Square => 1,
            Corners::Small => 3,
        },
        border: match look.border {
            Border::Windows => BORDER_DEFAULT,
            Border::Hidden => BORDER_NONE,
            Border::Accent => colour_ref(accent),
            Border::Colour => colour_ref(look.border_colour),
        },
        backdrop: match look.title_bar {
            TitleBar::Windows => 0,
            TitleBar::Acrylic => 3,
            TitleBar::DeepMica => 4,
        },
    }
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("window-look.json"))
}

fn load() -> Saved {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

static NOW: Mutex<Option<Saved>> = Mutex::new(None);
/// Counts every change of the choice; the page reads it again after a
/// "Reset everything".
static EPOCH: AtomicU32 = AtomicU32::new(0);

/// A look being tried on the windows without being chosen, and when the
/// page trying it last said it is still there.
static TRIED: Mutex<Option<(Saved, std::time::Instant)>> = Mutex::new(None);

/// What is chosen now.
pub fn current() -> Saved {
    NOW.lock_safe().get_or_insert_with(load).clone()
}

pub fn epoch() -> u32 {
    EPOCH.load(Ordering::Relaxed)
}

/// Saves the choice and puts it on the windows.
pub fn set(saved: &Saved) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(saved) {
            let _ = tzt_core::settings::write_whole(p, b);
        }
    }
    *NOW.lock_safe() = Some(saved.clone());
    *TRIED.lock_safe() = None;
    EPOCH.fetch_add(1, Ordering::Relaxed);
    start();
}

/// Shows `look` on the windows without saving it (`None`: the chosen one
/// again). The page that tries it calls [`preview_alive`] while it does;
/// when it stops, the chosen look comes back by itself.
pub fn preview(look: Option<&Saved>) {
    *TRIED.lock_safe() = look.map(|l| (l.clone(), std::time::Instant::now()));
    if look.is_some() {
        start();
    }
    wake();
}

/// The thread that dresses the windows (0: not started), to wake it.
static THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Wakes that thread now: a look was chosen or tried, or the windows on
/// screen changed.
fn wake() {
    #[cfg(windows)]
    #[allow(unsafe_code)]
    {
        let thread = THREAD.load(Ordering::Relaxed);
        if thread != 0 {
            // SAFETY: an empty message posted to a thread of this process.
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                    thread,
                    windows::Win32::UI::WindowsAndMessaging::WM_NULL,
                    windows::Win32::Foundation::WPARAM(0),
                    windows::Win32::Foundation::LPARAM(0),
                );
            }
        }
    }
}

/// The page trying a look is still showing.
pub fn preview_alive() {
    if let Some((_, seen)) = TRIED.lock_safe().as_mut() {
        *seen = std::time::Instant::now();
    }
}

/// What the windows should wear: the chosen look, or the one being tried.
fn showing() -> Saved {
    let mut tried = TRIED.lock_safe();
    match tried.as_ref() {
        Some((_, seen)) if seen.elapsed() > std::time::Duration::from_millis(1200) => {
            // The page that tried it is gone.
            *tried = None;
            current()
        }
        Some((look, _)) => look.clone(),
        None => current(),
    }
}

/// Windows' own look back ("Reset everything").
pub fn reset() {
    if current().any() {
        set(&Saved::default());
    }
    #[cfg(windows)]
    win::undress_all();
}

/// VANTA is quitting: every open window gets Windows' own look back. The
/// choice is kept for the next start.
pub fn leave() {
    #[cfg(windows)]
    if win::LEFT
        .compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed)
        .is_ok()
        && current().any()
    {
        win::undress_all();
    }
}

/// On VANTA's start, and whenever a look is chosen or tried: the thread
/// that dresses the windows, once.
pub fn start() {
    #[cfg(windows)]
    {
        static STARTED: std::sync::Once = std::sync::Once::new();
        if !crate::tweaks::is_windows_11() {
            return;
        }
        if !current().any() && TRIED.lock_safe().is_none() {
            return;
        }
        STARTED.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("window-look".into())
                .spawn(win::run);
        });
        wake();
    }
}

/// Windows' accent colour (its usual blue where it can't be read).
pub fn accent_colour() -> [u8; 3] {
    #[cfg(windows)]
    {
        win::accent()
    }
    #[cfg(not(windows))]
    {
        [0, 120, 215]
    }
}

#[cfg(windows)]
mod win {
    use super::{dress, showing, title_bars_here, Dress, PLAIN};
    use crate::lock_ext::LockSafe;
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;
    use std::time::Duration;
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmGetColorizationColor, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongW, GetWindowThreadProcessId, IsWindowVisible,
        EVENT_SYSTEM_FOREGROUND, GWL_EXSTYLE, GWL_STYLE, WINEVENT_OUTOFCONTEXT,
        WINEVENT_SKIPOWNPROCESS, WS_CAPTION, WS_EX_TOOLWINDOW,
    };

    const CORNER_PREFERENCE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(33);
    const BORDER_COLOR: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(34);
    const SYSTEMBACKDROP_TYPE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(38);

    /// Set once VANTA is quitting: nothing is dressed after that.
    pub(super) static LEFT: AtomicBool = AtomicBool::new(false);

    /// What the windows wear now, and which of them already do.
    struct Worn {
        dress: Dress,
        on: HashSet<isize>,
    }

    static WORN: Mutex<Option<Worn>> = Mutex::new(None);

    /// Whether `h` is an app's own window with a title bar, and not one of
    /// VANTA's.
    fn is_app_window(h: HWND) -> bool {
        // SAFETY: plain queries; Windows validates the handle.
        unsafe {
            if !IsWindowVisible(h).as_bool() {
                return false;
            }
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            if style & WS_CAPTION.0 != WS_CAPTION.0 || ex & WS_EX_TOOLWINDOW.0 != 0 {
                return false;
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(h, Some(&mut pid));
            pid != 0 && pid != GetCurrentProcessId()
        }
    }

    fn put(h: HWND, d: Dress) {
        let set = |what: DWMWINDOWATTRIBUTE, value: u32| {
            // SAFETY: `value` is live for the call and its size is passed;
            // Windows validates the handle.
            unsafe {
                crate::counters::count("windows: window attribute");
                let _ = DwmSetWindowAttribute(
                    h,
                    what,
                    std::ptr::from_ref(&value).cast(),
                    std::mem::size_of::<u32>() as u32,
                );
            }
        };
        set(CORNER_PREFERENCE, d.corners);
        set(BORDER_COLOR, d.border);
        if title_bars_here() {
            set(SYSTEMBACKDROP_TYPE, d.backdrop);
        }
    }

    fn top_windows() -> Vec<HWND> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: `l` is the list this call was given, alive until
            // `EnumWindows` returns.
            let list = unsafe { &mut *(l.0 as *mut Vec<HWND>) };
            list.push(h);
            BOOL(1)
        }
        let mut list: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes to `list`, which outlives the
        // call.
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(std::ptr::from_mut(&mut list) as isize));
        }
        list
    }

    /// Dresses one window, if it is an app's and isn't dressed yet.
    fn dress_one(h: HWND) {
        if LEFT.load(Ordering::Relaxed) {
            return;
        }
        let mut worn = WORN.lock_safe();
        let Some(worn) = worn.as_mut() else {
            return;
        };
        if worn.dress == PLAIN || worn.on.contains(&(h.0 as isize)) || !is_app_window(h) {
            return;
        }
        put(h, worn.dress);
        worn.on.insert(h.0 as isize);
    }

    /// Every open window: dressed as `d`, or given Windows' look back.
    fn dress_all(d: Dress) {
        let windows = top_windows();
        let mut worn = WORN.lock_safe();
        let before = worn.take();
        let mut on = HashSet::new();
        for h in windows {
            let key = h.0 as isize;
            let had = before.as_ref().is_some_and(|w| w.on.contains(&key));
            if d == PLAIN {
                // Only what VANTA dressed is touched.
                if had {
                    put(h, PLAIN);
                }
            } else if is_app_window(h) {
                put(h, d);
                on.insert(key);
            } else if had {
                put(h, PLAIN);
            }
        }
        *worn = Some(Worn { dress: d, on });
    }

    /// Windows' own look back on everything, now (quitting, or a reset).
    pub(super) fn undress_all() {
        // Not only what this run dressed: a run before it may have been
        // stopped without the chance to clean up.
        for h in top_windows() {
            if is_app_window(h) {
                put(h, PLAIN);
            }
        }
        if let Some(worn) = WORN.lock_safe().as_mut() {
            worn.dress = PLAIN;
            worn.on.clear();
        }
    }

    /// Windows' accent colour.
    pub(crate) fn accent() -> [u8; 3] {
        let (mut argb, mut opaque) = (0u32, BOOL(0));
        // SAFETY: both are live for the call.
        if unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) }.is_err() {
            return [0, 120, 215];
        }
        [(argb >> 16) as u8, (argb >> 8) as u8, argb as u8]
    }

    unsafe extern "system" fn came_forward(
        _hook: HWINEVENTHOOK,
        _event: u32,
        h: HWND,
        _object: i32,
        _child: i32,
        _thread: u32,
        _time: u32,
    ) {
        dress_one(h);
    }

    pub(super) fn run() {
        let mut hook: Option<HWINEVENTHOOK> = None;
        let mut last: Option<Dress> = None;
        // Asleep until a look is chosen or tried, the windows on screen
        // change (one may have opened without coming to the front), or
        // Windows' colours do.
        static SWEEP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        // SAFETY: no arguments.
        super::THREAD.store(
            unsafe { windows::Win32::System::Threading::GetCurrentThreadId() },
            Ordering::Relaxed,
        );
        crate::hub::on_window_change(|| {
            SWEEP.store(true, Ordering::Relaxed);
            super::wake();
        });
        crate::hub::on_news(|_| super::wake());
        loop {
            if LEFT.load(Ordering::Relaxed) {
                return;
            }
            let want = dress(&showing(), accent());
            if last != Some(want) {
                dress_all(want);
                last = Some(want);
                if want == PLAIN {
                    if let Some(h) = hook.take() {
                        // SAFETY: the hook this thread set.
                        unsafe {
                            let _ = UnhookWinEvent(h);
                        }
                    }
                } else if hook.is_none() {
                    // SAFETY: the callback is a plain function that lives
                    // as long as the program; it is called on this thread,
                    // from `rest` below.
                    let h = unsafe {
                        SetWinEventHook(
                            EVENT_SYSTEM_FOREGROUND,
                            EVENT_SYSTEM_FOREGROUND,
                            None,
                            Some(came_forward),
                            0,
                            0,
                            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                        )
                    };
                    hook = (!h.is_invalid()).then_some(h);
                }
            } else if want != PLAIN && SWEEP.swap(false, Ordering::Relaxed) {
                // Windows that opened without coming to the front.
                for h in top_windows() {
                    dress_one(h);
                }
                // Closed windows' handles aren't kept for ever.
                if let Some(worn) = WORN.lock_safe().as_mut() {
                    if worn.on.len() > 4000 {
                        worn.on.clear();
                    }
                }
            }
            // A look being tried goes away by itself when its page does:
            // only then is there a reason to look again without news.
            let trying = super::TRIED.lock_safe().is_some();
            crate::layered::rest(Duration::from_millis(if trying {
                250
            } else {
                u32::MAX as u64
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_own_look_changes_nothing() {
        let look = Saved::default();
        assert!(!look.any());
        assert_eq!(dress(&look, [1, 2, 3]), PLAIN);
    }

    #[test]
    fn a_colour_is_told_to_windows_blue_first() {
        assert_eq!(colour_ref([0x11, 0x22, 0x33]), 0x0033_2211);
        let look = Saved {
            border: Border::Colour,
            border_colour: [255, 0, 0],
            ..Saved::default()
        };
        assert_eq!(dress(&look, [0, 0, 0]).border, 0x0000_00FF);
        let accent = Saved {
            border: Border::Accent,
            ..Saved::default()
        };
        assert_eq!(dress(&accent, [0, 255, 0]).border, 0x0000_FF00);
        let hidden = Saved {
            border: Border::Hidden,
            ..Saved::default()
        };
        assert_eq!(dress(&hidden, [0, 0, 0]).border, BORDER_NONE);
    }

    #[test]
    fn each_choice_has_its_own_value() {
        let of = |corners, title_bar| {
            let d = dress(
                &Saved {
                    corners,
                    title_bar,
                    ..Saved::default()
                },
                [0, 0, 0],
            );
            (d.corners, d.backdrop)
        };
        assert_eq!(of(Corners::Square, TitleBar::Windows), (1, 0));
        assert_eq!(of(Corners::Small, TitleBar::Acrylic), (3, 3));
        assert_eq!(of(Corners::Windows, TitleBar::DeepMica), (0, 4));
    }

    #[test]
    fn a_choice_from_an_older_version_still_reads() {
        let saved: Saved = serde_json::from_str(r#"{"corners":"Square"}"#).unwrap();
        assert_eq!(saved.corners, Corners::Square);
        assert_eq!(saved.border, Border::Windows);
    }
}
