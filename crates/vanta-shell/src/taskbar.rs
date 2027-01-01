//! Hides the Windows taskbar while the VANTA bar is on and gives it back
//! (`04` S1.1).
//!
//! Auto-hide (which frees the work area) is combined with making the taskbar
//! window invisible and click-through. `ShowWindow(SW_HIDE)` does not work on
//! Windows 11 because Explorer shows the taskbar again.
//!
//! The user's auto-hide setting is kept in VANTA's change ledger (`01` §7,
//! under [`SOURCE`]): recorded the first time the taskbar is taken over and
//! taken back only when it is given back. If VANTA exits unexpectedly and
//! starts again, its own auto-hide setting is not mistaken for the user's.
//! So is Windows' search box, an icon meanwhile ([`search_as_icon`]).
//!
//! A port of Muelle 0.1.34's `crates/muelle-shell/src/taskbar.rs` (MIT); its
//! file of the original setting is the ledger here.

// `allow(unsafe_code)`: the taskbar's windows are reached through Win32
// calls with no safe wrapper.
#![allow(unsafe_code)]

use std::{mem::size_of, path::Path};

use vanta_core::debug::{append_debug_log_lvl, LogLevel};
use vanta_core::ledger::migrate::tray_icon;
use vanta_core::ledger::{windows::Windows, Change, Hive, Ledger, System, Target, Value};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONULL},
        UI::{
            Controls::TTM_POP,
            Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA},
            WindowsAndMessaging::{
                FindWindowExW, FindWindowW, GetAncestor, GetClassNameW, GetLayeredWindowAttributes,
                GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindow,
                IsWindowVisible, PostMessageW, SetLayeredWindowAttributes, SetWindowLongPtrW,
                ShowWindowAsync, GA_ROOT, GWL_EXSTYLE, GW_OWNER, LWA_ALPHA, SW_HIDE, WS_EX_LAYERED,
                WS_EX_TRANSPARENT,
            },
        },
    },
};

/// The ledger's source of the auto-hide setting the VANTA bar turns on.
pub const SOURCE: &str = "vanta-bar";

/// The ledger's source of the notification area's icons put out on the
/// taskbar, for the bar to show every one of them ([`icons_out`]).
pub const ICONS: &str = "vanta-bar-icons";

/// The ledger's source of the auto-hide setting turned on while a window
/// fills its screen ([`slide_away`]).
pub const FILLED: &str = "taskbar-full-window";

const PRIMARY: PCWSTR = w!("Shell_TrayWnd");
const SECONDARY: PCWSTR = w!("Shell_SecondaryTrayWnd");
const GHOST_STYLES: isize = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as isize;

fn log(dir: &Path, what: &str) {
    append_debug_log_lvl(dir, LogLevel::Warning, &format!("taskbar: {what}"));
}

/// Hides the taskbar on all monitors; `dir` is VANTA's data folder, where
/// the ledger keeps the user's auto-hide setting.
///
/// Idempotent; can be called again after Explorer restarts or Windows redraws
/// the taskbar.
pub fn take_over(dir: &Path) -> bool {
    let _ledger = vanta_core::ledger::lock();
    take_over_taskbars(&taskbars(), || match Ledger::open(dir, &Windows) {
        Ok(mut ledger) => match hide_automatically(&mut ledger, &mut Windows, SOURCE) {
            Ok(()) => {
                // Without it the bar works as well.
                if let Err(why) = search_as_icon(&mut ledger, &mut Windows) {
                    log(dir, &format!("the search box stays: {why}"));
                }
                true
            }
            Err(why) => {
                log(dir, &format!("auto-hide not turned on: {why}"));
                false
            }
        },
        Err(why) => {
            // Never hide the system taskbar unless the user's setting is
            // recorded, so that the guard can give it back after a crash.
            log(dir, &format!("the ledger cannot be read: {why}"));
            false
        }
    })
}

/// Whether Explorer has its taskbar up: at sign-in VANTA may be there first.
pub fn is_there() -> bool {
    // SAFETY: Read-only lookup of Explorer's primary taskbar.
    unsafe { FindWindowW(PRIMARY, None) }.is_ok()
}

/// Whether Explorer has restored the visibility of a taskbar window.
pub fn needs_visibility_repair() -> bool {
    taskbars().into_iter().any(|hwnd| !is_ghosted(hwnd))
}

fn take_over_taskbars(bars: &[HWND], auto_hide: impl FnOnce() -> bool) -> bool {
    // A logon task can run before Explorer creates Shell_TrayWnd. Recording
    // an absent shell's state would lose the user's original preference.
    // SAFETY: Read-only lookup; a secondary bar alone cannot supply GETSTATE.
    if bars.is_empty() || unsafe { FindWindowW(PRIMARY, None) }.is_err() {
        return false;
    }
    if autohide_enabled().is_none() || !auto_hide() {
        return false;
    }
    let mut hidden = true;
    for &hwnd in bars {
        hidden &= is_ghosted(hwnd) || set_ghost(hwnd, true);
    }
    dismiss_taskbar_tooltips(bars);
    hidden
}

/// Turns auto-hide on through the ledger, for `source`: what it was is
/// recorded the first time only.
fn hide_automatically(
    ledger: &mut Ledger,
    sys: &mut dyn System,
    source: &str,
) -> Result<(), String> {
    let on = Change {
        target: Target::TaskbarAutoHide,
        value: Value::Flag { on: true },
    };
    ledger.apply(sys, source, vec![on]).map_err(|f| f.why)
}

/// How Windows' taskbar shows Search: 0 hidden, 1 an icon, 2 a box, 3 an
/// icon and a label; not there: a box.
fn search_mode() -> Target {
    Target::Registry {
        hive: Hive::User,
        key: r"Software\Microsoft\Windows\CurrentVersion\Search".to_owned(),
        name: "SearchboxTaskbarMode".to_owned(),
    }
}

const SEARCH_ICON: u32 = 1;

/// Windows' search box made an icon, through the ledger as [`SOURCE`]'s:
/// with a box, Windows draws the words typed in Search where its hidden
/// taskbar has it, over the VANTA bar's icons; with an icon, in Search's
/// own window. Every other choice of the user's stays.
fn search_as_icon(ledger: &mut Ledger, sys: &mut dyn System) -> Result<(), String> {
    let target = search_mode();
    let now = sys.read(&target)?;
    if !(now.is(&Value::Missing) || now.is(&Value::dword(2))) {
        return Ok(());
    }
    let icon = Change {
        target,
        value: Value::dword(SEARCH_ICON),
    };
    ledger.apply(sys, SOURCE, vec![icon]).map_err(|f| f.why)
}

/// Windows' taskbar set to hide by itself (`on`) while a window fills its
/// screen (`07` P2's handy extras), or that setting back as it was, through
/// the ledger in `dir`. The taskbar stays Windows' own: nothing else about
/// it changes. Idempotent; whether it is as asked.
pub fn slide_away(dir: &Path, on: bool) -> bool {
    // SAFETY: Read-only lookup of Explorer's primary taskbar.
    let shell = unsafe { FindWindowW(PRIMARY, None) }.is_ok();
    if on && !shell {
        return false;
    }
    let _ledger = vanta_core::ledger::lock();
    let done = Ledger::open(dir, &Windows)
        .map_err(|why| format!("the ledger cannot be read: {why}"))
        .and_then(|mut ledger| {
            if on {
                hide_automatically(&mut ledger, &mut Windows, FILLED).map(|()| true)
            } else {
                put_back(&mut ledger, &mut Windows, FILLED, shell)
            }
        });
    done.unwrap_or_else(|why| {
        log(dir, &format!("auto-hide for a full window: {why}"));
        false
    })
}

/// Puts the notification area's icons `ids` out on Windows' taskbar, whose
/// icons the bar shows, through the ledger in `dir`. One that was put out
/// before and is tucked away again was so by the user: it stays. Whether
/// they are as asked.
pub fn icons_out(dir: &Path, ids: &[u64]) -> bool {
    let _ledger = vanta_core::ledger::lock();
    let done = Ledger::open(dir, &Windows)
        .map_err(|why| format!("the ledger cannot be read: {why}"))
        .and_then(|mut ledger| put_out(&mut ledger, &mut Windows, ids));
    done.map_err(|why| log(dir, &format!("the icons stay behind the arrow: {why}")))
        .is_ok()
}

fn put_out(ledger: &mut Ledger, sys: &mut dyn System, ids: &[u64]) -> Result<(), String> {
    let out = |id: &u64| Change {
        target: tray_icon(&id.to_string()),
        value: Value::dword(1),
    };
    let known = |c: &Change| {
        let mut entries = ledger.entries().iter();
        entries.any(|e| e.source == ICONS && e.target == c.target)
    };
    let changes: Vec<Change> = ids.iter().map(out).filter(|c| !known(c)).collect();
    if changes.is_empty() {
        return Ok(());
    }
    ledger.apply(sys, ICONS, changes).map_err(|f| f.why)
}

/// Each icon [`icons_out`] put out back where it was, by the ledger in
/// `dir`; one switched since stays as the user has it. Whether nothing is
/// left to put back.
pub fn icons_back(dir: &Path) -> bool {
    let _ledger = vanta_core::ledger::lock();
    let done = Ledger::open(dir, &Windows)
        .map_err(|why| format!("the ledger cannot be read: {why}"))
        .and_then(|mut ledger| tuck_back(&mut ledger, &mut Windows));
    done.map_err(|why| log(dir, &format!("the icons were not put back: {why}")))
        .is_ok()
}

fn tuck_back(ledger: &mut Ledger, sys: &mut dyn System) -> Result<(), String> {
    let mut switched = Vec::new();
    for e in ledger.entries().iter().filter(|e| e.source == ICONS) {
        if !sys.read(&e.target)?.is(&Value::dword(1)) {
            switched.push(e.target.clone());
        }
    }
    for target in &switched {
        ledger.forget(ICONS, target);
    }
    // Saves what was forgotten too.
    ledger.undo(sys, ICONS).map_err(|f| f.why)
}

/// The user's auto-hide setting back as it was before `source`, once there
/// is a shell to take it; without one the record stays for the next
/// give-back. Whether nothing is left to put back.
fn put_back(
    ledger: &mut Ledger,
    sys: &mut dyn System,
    source: &str,
    shell: bool,
) -> Result<bool, String> {
    if !ledger.has(source) {
        return Ok(true);
    }
    if !shell {
        return Ok(false);
    }
    // Search shown otherwise since is the user's choice: it stays.
    let search = search_mode();
    if !sys.read(&search)?.is(&Value::dword(SEARCH_ICON)) {
        ledger.forget(source, &search);
    }
    ledger.undo(sys, source).map(|()| true).map_err(|f| f.why)
}

/// Shows the taskbar again and puts back the user's auto-hide setting
/// from the ledger in `dir`, which then forgets it. Without a record,
/// reveals the taskbar but preserves Windows' current preference.
/// Whether both happened.
pub fn give_back(dir: &Path) -> bool {
    let bars = taskbars();
    // SAFETY: Read-only lookup of Explorer's primary taskbar.
    let shell = !bars.is_empty() && unsafe { FindWindowW(PRIMARY, None) }.is_ok();
    let mut shown = true;
    for hwnd in bars {
        shown &= set_ghost(hwnd, false);
    }
    // Recover visibility even if the ledger cannot be read; keep the
    // record then and report failure.
    let _ledger = vanta_core::ledger::lock();
    let put = match Ledger::open(dir, &Windows) {
        Ok(mut ledger) => {
            let icons = tuck_back(&mut ledger, &mut Windows);
            put_back(&mut ledger, &mut Windows, SOURCE, shell).and_then(|done| icons.map(|()| done))
        }
        Err(why) => Err(format!("the ledger cannot be read: {why}")),
    };
    match put {
        Ok(done) => shown && done,
        Err(why) => {
            log(dir, &format!("auto-hide not put back: {why}"));
            false
        }
    }
}

/// Where each taskbar is now, in screen pixels: the primary first.
pub fn places() -> Vec<RECT> {
    taskbars()
        .into_iter()
        .filter_map(|hwnd| {
            let mut rect = RECT::default();
            // SAFETY: `rect` is a valid out parameter; a gone window fails the call.
            unsafe { GetWindowRect(hwnd, &mut rect) }
                .is_ok()
                .then_some(rect)
        })
        .collect()
}

/// Whether `hwnd` is a taskbar VANTA has hidden. Windows still gives it the
/// foreground when nothing else can take it (the last window closes, a
/// full-screen app ends), and its focused "^" button then shows its tooltip,
/// "Show hidden icons", in a popup of its own over the desktop.
#[must_use]
pub fn is_hidden(hwnd: HWND) -> bool {
    hidden_root(hwnd, &taskbars()).is_some()
}

/// Whether `hwnd` is a monitor's taskbar or one of its child controls.
#[must_use]
pub fn is_taskbar(hwnd: HWND) -> bool {
    // Focus may belong to an internal taskbar control, not Shell_TrayWnd.
    // GA_ROOT follows parents only: owned flyouts remain independent windows.
    // SAFETY: Read-only lookup; invalid/destroyed handles yield no match.
    taskbars().contains(&unsafe { GetAncestor(hwnd, GA_ROOT) })
}

fn hidden_root(hwnd: HWND, bars: &[HWND]) -> Option<HWND> {
    // SAFETY: Read-only lookup; invalid/destroyed handles yield no match.
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    bars.contains(&root)
        .then_some(root)
        .filter(|&bar| is_ghosted(bar))
}

/// Dismisses residual tooltips owned by a taskbar VANTA has hidden, native
/// and XAML ones: at sign-in Windows gives the last screen's taskbar the
/// focus, and its Start button's tooltip then stayed over the bar until the
/// next key or click. Called when the pointer enters the bar and a few times
/// after the taskbar went or had the foreground, never per mouse move/frame.
/// Leaves all other apps' tooltips and the notification-area flyout alone;
/// no synchronous Explorer call.
pub fn dismiss_hidden_tooltips() {
    dismiss_taskbar_tooltips(&taskbars());
}

fn dismiss_taskbar_tooltips(bars: &[HWND]) {
    if !bars.iter().any(|&bar| is_ghosted(bar)) {
        return;
    }
    // SAFETY: Read-only class/owner/PID checks, then a pointer-free asynchronous
    // standard control message, or an asynchronous hide of a popup shown. No
    // injection, remote memory or focus changes.
    unsafe {
        for class in [w!("tooltips_class32"), XAML_POPUP] {
            let mut previous = None;
            while let Ok(tip) = FindWindowExW(None, previous, class, None) {
                previous = Some(tip);
                let Some(bar) = GetWindow(tip, GW_OWNER)
                    .ok()
                    .and_then(|owner| hidden_root(owner, bars))
                else {
                    continue;
                };
                let (mut bar_pid, mut tip_pid) = (0, 0);
                GetWindowThreadProcessId(bar, Some(&mut bar_pid));
                GetWindowThreadProcessId(tip, Some(&mut tip_pid));
                if bar_pid == 0 || bar_pid != tip_pid {
                    continue;
                }
                if class != XAML_POPUP {
                    let _ = PostMessageW(Some(tip), TTM_POP, WPARAM(0), LPARAM(0));
                } else if IsWindowVisible(tip).as_bool() {
                    let _ = ShowWindowAsync(tip, SW_HIDE);
                }
            }
        }
    }
}

/// Windows 11 draws the taskbar's tooltips in XAML popups of their own, not
/// in `tooltips_class32`. Its "^" button gets the keyboard focus back when
/// the hidden-icons flyout closes, and its "Show hidden icons" tooltip then
/// showed alone at the bottom of the screen, over the invisible taskbar.
///
/// Call when a window moves: hides such a popup of Explorer's in the lower
/// half of a display whose taskbar VANTA has hidden. Explorer's other
/// popups, such as the tooltips of the hidden-icons flyout, stay. One class
/// check for any other window.
pub fn hide_ghost_popup(hwnd: HWND) {
    if class_name(hwnd) != XAML_POPUP_CLASS {
        return;
    }
    let mut rect = RECT::default();
    // SAFETY: `rect` is a valid out parameter; a gone window fails the call.
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err()
        || rect.right <= rect.left
        || rect.bottom <= rect.top
    {
        return;
    }
    let center = POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    };
    let Some(screen) = screen_at(center) else {
        return;
    };
    let process = |window: HWND| {
        let mut pid = 0;
        // SAFETY: Read-only lookup; a gone window leaves `pid` at 0.
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        pid
    };
    let popup_pid = process(hwnd);
    let over_hidden_taskbar = taskbars().into_iter().any(|bar| {
        let mut bar_rect = RECT::default();
        // SAFETY: As above.
        unsafe { GetWindowRect(bar, &mut bar_rect) }.is_ok()
            && popup_pid != 0
            && process(bar) == popup_pid
            && is_ghosted(bar)
            && is_taskbar_of(screen, bar_rect)
    });
    if over_hidden_taskbar && in_lower_half(screen, center) {
        // SAFETY: Asynchronous, so Explorer being busy never blocks VANTA.
        unsafe {
            let _ = ShowWindowAsync(hwnd, SW_HIDE);
        }
    }
}

const XAML_POPUP_CLASS: &str = "Xaml_WindowedPopupClass";
const XAML_POPUP: PCWSTR = w!("Xaml_WindowedPopupClass");

/// The class of `hwnd` (Muelle's `tracker::class_name`).
fn class_name(hwnd: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: the buffer lives through the call, which writes within it.
    let n = unsafe { GetClassNameW(hwnd, &mut name) };
    String::from_utf16_lossy(&name[..usize::try_from(n).unwrap_or(0)])
}

/// The whole of the monitor at `point` (Muelle's `system::monitor_at`).
pub(crate) fn screen_at(point: POINT) -> Option<RECT> {
    // SAFETY: a plain lookup; the info is ours, its size set.
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONULL);
        if monitor.is_invalid() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)
    }
}

/// Whether the taskbar at `bar` is `screen`'s: its top edge is there, also
/// while it has slid out of it by itself, all but two pixels of it past the
/// screen's foot or on the screen below.
fn is_taskbar_of(screen: RECT, bar: RECT) -> bool {
    let x = bar.left + (bar.right - bar.left) / 2;
    (screen.left..screen.right).contains(&x) && (screen.top..screen.bottom).contains(&bar.top)
}

fn in_lower_half(screen: RECT, point: POINT) -> bool {
    point.y >= screen.top + (screen.bottom - screen.top) / 2
}

fn taskbars() -> Vec<HWND> {
    let mut found = Vec::new();
    // SAFETY: Read-only calls with valid static strings.
    unsafe {
        if let Ok(hwnd) = FindWindowW(PRIMARY, None) {
            found.push(hwnd);
        }
        let mut previous = None;
        while let Ok(hwnd) = FindWindowExW(None, previous, SECONDARY, None) {
            found.push(hwnd);
            previous = Some(hwnd);
        }
    }
    found
}

fn appbar_data() -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: taskbars().first().copied().unwrap_or_default(),
        ..Default::default()
    }
}

fn autohide_enabled() -> Option<bool> {
    let mut data = appbar_data();
    // SAFETY: `data` is a valid APPBARDATA with its size initialized.
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) };
    // An absent/replaced shell must not be mistaken for autohide being off.
    // SAFETY: Read-only lookups.
    let present = unsafe {
        !data.hWnd.is_invalid()
            && IsWindow(Some(data.hWnd)).as_bool()
            && FindWindowW(PRIMARY, None).ok() == Some(data.hWnd)
    };
    present.then_some(state as u32 & ABS_AUTOHIDE != 0)
}

fn set_ghost(hwnd: HWND, ghost: bool) -> bool {
    // SAFETY: `hwnd` comes from FindWindow; if the window no longer exists, the calls have no effect.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ghost {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | GHOST_STYLES);
            if SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA).is_err() {
                return false;
            }
        } else if style & GHOST_STYLES != 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style & !GHOST_STYLES);
        }
    }
    if ghost {
        is_ghosted(hwnd)
    } else {
        // SAFETY: Read-only verification; destroyed handles must not pass.
        unsafe {
            IsWindow(Some(hwnd)).as_bool()
                && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & GHOST_STYLES == 0
        }
    }
}

fn is_ghosted(hwnd: HWND) -> bool {
    // SAFETY: Read-only queries with valid outputs. A destroyed window fails the check.
    unsafe {
        if GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & GHOST_STYLES != GHOST_STYLES {
            return false;
        }
        let mut alpha = 255;
        let mut flags = Default::default();
        GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
            && alpha == 0
            && flags.contains(LWA_ALPHA)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::ledger::Memory;
    use windows::Win32::Foundation::LRESULT;

    fn auto_hide(on: bool) -> Memory {
        let mut m = Memory::default();
        m.state.insert(Target::TaskbarAutoHide, Value::Flag { on });
        m
    }

    #[test]
    fn only_popups_low_on_a_hidden_taskbars_display_are_its_tooltips() {
        let left = RECT {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
        };
        // The taskbar's "Show hidden icons" tooltip, above where it would be.
        assert!(in_lower_half(left, POINT { x: 3450, y: 2033 }));
        // The tooltips of the hidden-icons flyout, high on the screen.
        assert!(!in_lower_half(left, POINT { x: 3200, y: 42 }));
        let taskbar = RECT {
            left: 0,
            top: 2076,
            right: 3840,
            bottom: 2160,
        };
        assert!(is_taskbar_of(left, taskbar));
        // Slid out: past the screen's foot, on the screen below if there is
        // one.
        let out = RECT {
            top: 2158,
            bottom: 2242,
            ..taskbar
        };
        assert!(is_taskbar_of(left, out));
        let below = RECT {
            top: 2160,
            bottom: 4320,
            ..left
        };
        assert!(!is_taskbar_of(below, out));
        let right = RECT {
            left: 3840,
            top: 0,
            right: 7680,
            bottom: 2160,
        };
        assert!(!is_taskbar_of(right, taskbar));
    }

    /// Every icon out for the bar, and back as each was: tucked away by
    /// Windows, or by the user; one switched meanwhile is left alone.
    #[test]
    fn icons_put_out_go_back_as_they_were() {
        let mut sys = Memory::default();
        let mut ledger = Ledger::in_memory();
        let icon = |id: u64| tray_icon(&id.to_string());
        sys.state.insert(icon(2), Value::dword(0));
        put_out(&mut ledger, &mut sys, &[1, 2, 3]).unwrap();
        for id in 1..=3 {
            assert_eq!(sys.get(&icon(id)), Value::dword(1));
        }
        // The user tucks one away: it is not put out again.
        sys.state.insert(icon(3), Value::dword(0));
        put_out(&mut ledger, &mut sys, &[3, 4]).unwrap();
        assert_eq!(sys.get(&icon(3)), Value::dword(0));
        assert_eq!(sys.get(&icon(4)), Value::dword(1));
        tuck_back(&mut ledger, &mut sys).unwrap();
        assert_eq!(sys.get(&icon(1)), Value::Missing);
        assert_eq!(sys.get(&icon(2)), Value::dword(0));
        assert_eq!(sys.get(&icon(3)), Value::dword(0));
        assert_eq!(sys.get(&icon(4)), Value::Missing);
        assert!(!ledger.has(ICONS));
        tuck_back(&mut ledger, &mut sys).unwrap();
    }

    /// The ledger records the user's setting the first time only (a start
    /// after a crash finds its own "on"), and puts it back.
    #[test]
    fn restoration_puts_back_both_original_preferences_and_forgets_them() {
        for user in [false, true] {
            let mut sys = auto_hide(user);
            let mut ledger = Ledger::in_memory();
            hide_automatically(&mut ledger, &mut sys, SOURCE).unwrap();
            assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: true });
            assert_eq!(ledger.has(SOURCE), !user, "recorded only when it changed");
            hide_automatically(&mut ledger, &mut sys, SOURCE).unwrap();
            let before: Vec<_> = ledger.entries().iter().map(|e| e.before.clone()).collect();
            if user {
                assert!(before.is_empty());
            } else {
                assert_eq!(before, [Value::Flag { on: false }]);
            }
            assert_eq!(put_back(&mut ledger, &mut sys, SOURCE, true), Ok(true));
            assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: user });
            assert!(!ledger.has(SOURCE));
            assert_eq!(put_back(&mut ledger, &mut sys, SOURCE, true), Ok(true));
        }
    }

    #[test]
    fn a_missing_shell_or_failed_restoration_keeps_the_original_for_retry() {
        let mut sys = auto_hide(false);
        let mut ledger = Ledger::in_memory();
        hide_automatically(&mut ledger, &mut sys, SOURCE).unwrap();
        assert_eq!(put_back(&mut ledger, &mut sys, SOURCE, false), Ok(false));
        assert!(ledger.has(SOURCE));
        sys.refused.push(Target::TaskbarAutoHide);
        assert!(put_back(&mut ledger, &mut sys, SOURCE, true).is_err());
        assert!(ledger.has(SOURCE));
        assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: true });
        sys.refused.clear();
        assert_eq!(put_back(&mut ledger, &mut sys, SOURCE, true), Ok(true));
        assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: false });
    }

    /// The VANTA bar and a window that fills its screen both hide it; in
    /// whatever order they start and end, it stays hidden while one needs
    /// it, and the user's setting comes back with the last.
    #[test]
    fn the_bar_and_a_full_window_each_keep_it_hidden_for_themselves() {
        for (first, second) in [(SOURCE, FILLED), (FILLED, SOURCE)] {
            for (gone, left) in [(first, second), (second, first)] {
                let mut sys = auto_hide(false);
                let mut ledger = Ledger::in_memory();
                for s in [first, second] {
                    hide_automatically(&mut ledger, &mut sys, s).unwrap();
                }
                assert_eq!(put_back(&mut ledger, &mut sys, gone, true), Ok(true));
                assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: true });
                assert_eq!(put_back(&mut ledger, &mut sys, left, true), Ok(true));
                assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: false });
            }
        }
    }

    /// Windows' search box, which it drew over the VANTA bar's icons
    /// (0.2.0), is an icon while the bar is on, and then a box again.
    #[test]
    fn windows_search_box_is_an_icon_while_the_bar_is_on() {
        let (absent, value) = (Value::Missing, Value::dword);
        for (user, meanwhile) in [
            (absent.clone(), value(1)),
            (value(0), value(0)),
            (value(1), value(1)),
            (value(2), value(1)),
            (value(3), value(3)),
        ] {
            let mut sys = auto_hide(false);
            sys.state.insert(search_mode(), user.clone());
            let mut ledger = Ledger::in_memory();
            // Again after Explorer started again, or VANTA did.
            for _ in 0..2 {
                hide_automatically(&mut ledger, &mut sys, SOURCE).unwrap();
                search_as_icon(&mut ledger, &mut sys).unwrap();
                assert_eq!(sys.get(&search_mode()), meanwhile);
            }
            assert_eq!(put_back(&mut ledger, &mut sys, SOURCE, true), Ok(true));
            assert_eq!(sys.get(&search_mode()), user);
            assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: false });
            assert!(!ledger.has(SOURCE));
        }
        // Chosen in Windows' settings while the bar is on: that stays.
        let mut sys = auto_hide(false);
        sys.state.insert(search_mode(), value(2));
        let mut ledger = Ledger::in_memory();
        hide_automatically(&mut ledger, &mut sys, SOURCE).unwrap();
        search_as_icon(&mut ledger, &mut sys).unwrap();
        sys.state.insert(search_mode(), value(0));
        assert_eq!(put_back(&mut ledger, &mut sys, SOURCE, true), Ok(true));
        assert_eq!(sys.get(&search_mode()), value(0));
        assert_eq!(sys.get(&Target::TaskbarAutoHide), Value::Flag { on: false });
        assert!(!ledger.has(SOURCE));
    }

    #[test]
    fn a_refused_auto_hide_is_not_reported_as_taken_over() {
        let mut sys = auto_hide(false);
        sys.refused.push(Target::TaskbarAutoHide);
        let mut ledger = Ledger::in_memory();
        assert!(hide_automatically(&mut ledger, &mut sys, SOURCE).is_err());
        assert!(!ledger.has(SOURCE));
    }

    #[test]
    fn an_absent_shell_does_not_record_a_false_original_taskbar_state() {
        let mut asked = false;
        assert!(!take_over_taskbars(&[], || {
            asked = true;
            true
        }));
        assert!(!asked);
    }

    #[test]
    fn a_destroyed_taskbar_is_not_reported_as_successfully_hidden() {
        assert!(!set_ghost(HWND::default(), true));
        assert!(!set_ghost(HWND::default(), false));
    }

    #[test]
    fn ghost_visibility_is_verified_and_can_be_restored() -> windows::core::Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_POPUP};
        // A hidden test window, never the user's real taskbar.
        // SAFETY: a test-owned window, destroyed before the checks.
        unsafe {
            let window = CreateWindowExW(
                Default::default(),
                w!("STATIC"),
                w!("VANTA taskbar test"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?;
            let initially_ghosted = is_ghosted(window);
            let hidden = set_ghost(window, true);
            SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)?;
            let reset_was_detected = !is_ghosted(window);
            let hidden_again = set_ghost(window, true);
            let restored = set_ghost(window, false);
            let styles = GetWindowLongPtrW(window, GWL_EXSTYLE);
            let _ = DestroyWindow(window);
            assert!(!initially_ghosted);
            assert!(hidden);
            assert!(reset_was_detected);
            assert!(hidden_again);
            assert!(restored);
            assert_eq!(styles & GHOST_STYLES, 0);
        }
        Ok(())
    }

    #[test]
    fn tooltip_cleanup_targets_only_the_hidden_taskbars_owned_control() -> windows::core::Result<()>
    {
        use windows::Win32::UI::{
            Controls::{InitCommonControlsEx, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX},
            WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, PeekMessageW, MSG, PM_REMOVE, WS_CHILD, WS_POPUP,
            },
        };
        struct Windows(Vec<HWND>);
        impl Drop for Windows {
            fn drop(&mut self) {
                for &hwnd in self.0.iter().rev() {
                    // SAFETY: Test-owned windows only, destroyed child-first.
                    unsafe {
                        let _ = DestroyWindow(hwnd);
                    }
                }
            }
        }
        let mut owned = Windows(Vec::new());
        let mut create = |class, style, parent| -> windows::core::Result<HWND> {
            // SAFETY: Hidden offscreen test windows, never the real taskbar.
            let hwnd = unsafe {
                CreateWindowExW(
                    Default::default(),
                    class,
                    w!(""),
                    style,
                    -32000,
                    -32000,
                    1,
                    1,
                    parent,
                    None,
                    None,
                    None,
                )?
            };
            owned.0.push(hwnd);
            Ok(hwnd)
        };
        // SAFETY: Valid initialized size; registers the native tooltip class.
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            })
            .ok()?;
        }
        let bar = create(w!("STATIC"), WS_POPUP, None)?;
        let child = create(w!("STATIC"), WS_CHILD, Some(bar))?;
        let foreign = create(w!("STATIC"), WS_POPUP, None)?;
        let flyout = create(w!("STATIC"), WS_POPUP, Some(bar))?;
        let tip = create(w!("tooltips_class32"), WS_POPUP, Some(child))?;
        let foreign_tip = create(w!("tooltips_class32"), WS_POPUP, Some(foreign))?;
        let unowned_tip = create(w!("tooltips_class32"), WS_POPUP, None)?;
        let flyout_tip = create(w!("tooltips_class32"), WS_POPUP, Some(flyout))?;
        let has_pop = |hwnd| {
            // SAFETY: Reads only the test thread's messages for its own HWND.
            unsafe {
                PeekMessageW(&mut MSG::default(), Some(hwnd), TTM_POP, TTM_POP, PM_REMOVE).as_bool()
            }
        };
        assert_eq!(hidden_root(child, &[bar]), None);
        dismiss_taskbar_tooltips(&[bar]);
        assert!(!has_pop(tip));
        assert!(set_ghost(bar, true));
        assert_eq!(hidden_root(child, &[bar]), Some(bar));
        assert_eq!(hidden_root(flyout, &[bar]), None);
        assert_eq!(hidden_root(HWND::default(), &[bar]), None);
        dismiss_taskbar_tooltips(&[bar]);
        assert!(has_pop(tip));
        for untouched in [foreign_tip, unowned_tip, flyout_tip] {
            assert!(!has_pop(untouched));
        }
        assert!(set_ghost(bar, false));
        dismiss_taskbar_tooltips(&[bar]);
        assert!(!has_pop(tip));
        Ok(())
    }

    /// Windows 11's own tooltips are popups of XAML's: the hidden taskbar's
    /// goes, one of another window's stays.
    #[test]
    fn a_hidden_taskbars_xaml_tooltip_goes_and_no_other() -> windows::core::Result<()> {
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
            RegisterClassW, MSG, PM_REMOVE, WINDOW_STYLE, WNDCLASSW, WS_EX_NOACTIVATE, WS_POPUP,
            WS_VISIBLE,
        };
        unsafe extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            // SAFETY: what Windows gave this window.
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let class = WNDCLASSW {
            lpfnWndProc: Some(plain),
            lpszClassName: XAML_POPUP,
            ..Default::default()
        };
        // SAFETY: a class of this program's own, its name static.
        assert_ne!(unsafe { RegisterClassW(&class) }, 0);
        let create = |class, style: WINDOW_STYLE, owner| {
            // SAFETY: test windows off every screen, never the real taskbar.
            unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    class,
                    w!(""),
                    WS_POPUP | style,
                    -32000,
                    -32000,
                    1,
                    1,
                    owner,
                    None,
                    None,
                    None,
                )
            }
        };
        let hidden = create(w!("STATIC"), WINDOW_STYLE(0), None)?;
        let other = create(w!("STATIC"), WINDOW_STYLE(0), None)?;
        let tip = create(XAML_POPUP, WS_VISIBLE, Some(hidden))?;
        let others = create(XAML_POPUP, WS_VISIBLE, Some(other))?;
        let shown = |h| {
            // SAFETY: this thread's own windows and messages.
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                IsWindowVisible(h).as_bool()
            }
        };
        dismiss_taskbar_tooltips(&[hidden]);
        let while_it_shows = shown(tip);
        assert!(set_ghost(hidden, true));
        dismiss_taskbar_tooltips(&[hidden]);
        let after = (shown(tip), shown(others));
        for h in [tip, others, hidden, other] {
            // SAFETY: test-owned windows, destroyed child-first.
            unsafe { DestroyWindow(h)? };
        }
        assert!(while_it_shows, "a taskbar that shows keeps its tooltip");
        assert_eq!(after, (false, true));
        Ok(())
    }
}
