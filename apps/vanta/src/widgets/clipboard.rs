//! The clipboard's history: the last texts copied, to copy again with a
//! click.
//!
//! Windows tells a hidden window each time the clipboard changes; nothing
//! is looked at between. What a password manager marks as private (the
//! three marks they use) is never read. The history lives in memory only:
//! it is never written to a file, and it is gone when the piece is turned
//! off or VANTA closes. Text only.

use crate::lock_ext::LockSafe;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// How many texts are kept.
pub const KEPT: usize = 25;
/// The longest text kept (UTF-16 units): a longer copy is a document, not
/// something to pick from a list.
pub const LONGEST: usize = 200_000;

/// The texts, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    pub items: VecDeque<String>,
}

impl History {
    /// A text was copied. One already kept moves to the top instead of
    /// being kept twice; blank text is not kept.
    pub fn push(&mut self, text: String) {
        if text.trim().is_empty() {
            return;
        }
        self.items.retain(|t| *t != text);
        self.items.push_front(text);
        self.items.truncate(KEPT);
    }

    pub fn remove(&mut self, index: usize) {
        let _ = self.items.remove(index);
    }
}

/// A text as a row shows it: one line, its blank runs closed up, cut at
/// `most` characters.
pub fn preview(text: &str, most: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    for word in text.split_whitespace() {
        if count > 0 {
            out.push(' ');
            count += 1;
        }
        for c in word.chars() {
            if count >= most {
                out.push('…');
                return out;
            }
            out.push(c);
            count += 1;
        }
    }
    out
}

static HISTORY: Mutex<History> = Mutex::new(History {
    items: VecDeque::new(),
});

/// Goes up each time the history changes.
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// How often the history has changed: to see that it did without reading it.
pub fn changes() -> u64 {
    CHANGES.load(Ordering::Relaxed)
}

/// The history, about to be changed.
fn changing() -> std::sync::MutexGuard<'static, History> {
    CHANGES.fetch_add(1, Ordering::Relaxed);
    HISTORY.lock_safe()
}

/// The history now.
pub fn list() -> Vec<String> {
    HISTORY.lock_safe().items.iter().cloned().collect()
}

/// Forgets one text.
pub fn forget(index: usize) {
    changing().remove(index);
}

/// Forgets them all.
pub fn clear() {
    changing().items.clear();
}

/// Puts a kept text back on the clipboard, to paste where it is wanted.
pub fn copy(index: usize) -> bool {
    let Some(text) = HISTORY.lock_safe().items.get(index).cloned() else {
        return false;
    };
    copy_text(&text)
}

/// Puts `text` on the clipboard.
pub fn copy_text(text: &str) -> bool {
    #[cfg(windows)]
    {
        win::write(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        false
    }
}

/// Starts listening, or stops and forgets everything.
pub fn listen(on: bool) {
    #[cfg(windows)]
    win::listen(on);
    if !on {
        clear();
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls, each with its reason beside it.
mod win {
    use super::LONGEST;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::DataExchange::{
        AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
        IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW,
        RemoveClipboardFormatListener, SetClipboardData,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostMessageW, PostQuitMessage, RegisterClassW, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_CLOSE, WM_DESTROY, WNDCLASSW,
    };

    const CF_UNICODETEXT: u32 = 13;
    const WM_CLIPBOARDUPDATE: u32 = 0x031D;

    /// The listening window (0: not listening).
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    /// The clipboard, open until dropped.
    struct Open;

    impl Open {
        fn new(owner: Option<HWND>) -> Option<Open> {
            // Another program may hold it for a moment: a few tries.
            for _ in 0..5 {
                // SAFETY: opened here, closed in `drop`.
                if unsafe { OpenClipboard(owner) }.is_ok() {
                    return Some(Open);
                }
                std::thread::sleep(std::time::Duration::from_millis(15));
            }
            None
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: opened by this thread in `new`.
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    fn has(format: u32) -> bool {
        // SAFETY: a plain question.
        format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    /// What was copied is marked as not for histories (password managers
    /// and private windows do this).
    fn private(_open: &Open) -> bool {
        // SAFETY: names registered (or found) with Windows; the clipboard
        // is open for the read, and the value's memory is locked while
        // its first four bytes are read.
        unsafe {
            if has(RegisterClipboardFormatW(w!(
                "ExcludeClipboardContentFromMonitorProcessing"
            ))) || has(RegisterClipboardFormatW(w!("Clipboard Viewer Ignore")))
            {
                return true;
            }
            let allowed = RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory"));
            if !has(allowed) {
                return false;
            }
            let Ok(handle) = GetClipboardData(allowed) else {
                return true;
            };
            let global = HGLOBAL(handle.0);
            if GlobalSize(global) < 4 {
                return true;
            }
            let p = GlobalLock(global).cast::<u32>();
            if p.is_null() {
                return true;
            }
            let value = p.read_unaligned();
            let _ = GlobalUnlock(global);
            value == 0
        }
    }

    fn read(owner: HWND) -> Option<String> {
        if !has(CF_UNICODETEXT) {
            return None;
        }
        let open = Open::new(Some(owner))?;
        if private(&open) {
            return None;
        }
        // SAFETY: the clipboard is open; the memory is locked for the read
        // and its size bounds it.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let global = HGLOBAL(handle.0);
            let units = GlobalSize(global) / 2;
            if units == 0 || units > LONGEST {
                return None;
            }
            let p = GlobalLock(global).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(p, units);
            let len = all.iter().position(|c| *c == 0).unwrap_or(units);
            let text = String::from_utf16_lossy(&all[..len]);
            let _ = GlobalUnlock(global);
            Some(text)
        }
    }

    pub fn write(text: &str) -> bool {
        let units: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        let Some(_open) = Open::new(None) else {
            return false;
        };
        // SAFETY: memory allocated here, filled within its size, and
        // handed to the clipboard (which then owns it); freed here only
        // when the clipboard did not take it.
        unsafe {
            let Ok(global) = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2) else {
                return false;
            };
            let p = GlobalLock(global).cast::<u16>();
            if p.is_null() {
                let _ = GlobalFree(Some(global));
                return false;
            }
            std::ptr::copy_nonoverlapping(units.as_ptr(), p, units.len());
            let _ = GlobalUnlock(global);
            let _ = EmptyClipboard();
            if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(global.0))).is_err() {
                let _ = GlobalFree(Some(global));
                return false;
            }
            true
        }
    }

    extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_CLIPBOARDUPDATE => {
                if let Some(text) = read(hwnd) {
                    super::changing().push(text);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                // SAFETY: our own window.
                unsafe {
                    let _ = RemoveClipboardFormatListener(hwnd);
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                // SAFETY: ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            // SAFETY: the default handling of a message for our window.
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    /// Listens until told to stop. Gives back its window, or 0 when it
    /// never had one.
    fn run() -> isize {
        // SAFETY: a window class and a message-only window of this thread,
        // asked to be told of clipboard changes, and this thread's message
        // loop, which sleeps until a message comes.
        unsafe {
            let Ok(instance) = GetModuleHandleW(None) else {
                return 0;
            };
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                hInstance: instance.into(),
                lpszClassName: w!("VantaClipboard"),
                ..Default::default()
            };
            // A second registration fails harmlessly.
            RegisterClassW(&class);
            let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("VantaClipboard"),
                w!(""),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            ) else {
                return 0;
            };
            if AddClipboardFormatListener(hwnd).is_err() {
                let _ = DestroyWindow(hwnd);
                return 0;
            }
            // Turned off while this thread was starting: stop at once.
            if WINDOW
                .compare_exchange(-1, hwnd.0 as isize, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
            hwnd.0 as isize
        }
    }

    /// What the listening thread leaves behind as it ends: nothing, unless
    /// the mark is still its own. Turned off and on again quickly, a new
    /// thread's mark is already there and must stay.
    fn ended(window: &AtomicIsize, own: isize) {
        // With a window, its mark; without, the "starting" mark it never
        // got past.
        let mine = if own == 0 { -1 } else { own };
        let _ = window.compare_exchange(mine, 0, Ordering::AcqRel, Ordering::Acquire);
    }

    #[cfg(test)]
    pub fn ended_for_test(window: &AtomicIsize, own: isize) {
        ended(window, own);
    }

    pub fn listen(on: bool) {
        if on {
            // -1: starting.
            if WINDOW
                .compare_exchange(0, -1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                let started = std::thread::Builder::new()
                    .name("clipboard".into())
                    .spawn(|| {
                        let own = run();
                        ended(&WINDOW, own);
                    });
                if started.is_err() {
                    WINDOW.store(0, Ordering::Release);
                }
            }
        } else {
            let hwnd = WINDOW.swap(0, Ordering::AcqRel);
            if hwnd > 0 {
                // SAFETY: our own window, on its own thread; if it is gone
                // already the message goes nowhere.
                unsafe {
                    let _ =
                        PostMessageW(Some(HWND(hwnd as *mut _)), WM_CLOSE, WPARAM(0), LPARAM(0));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn a_listener_that_ends_late_leaves_the_next_ones_mark() {
        use std::sync::atomic::{AtomicIsize, Ordering};
        // Its own window's mark is cleared.
        let w = AtomicIsize::new(500);
        win::ended_for_test(&w, 500);
        assert_eq!(w.load(Ordering::Acquire), 0);
        // It never had a window and nothing came after: cleared.
        let w = AtomicIsize::new(-1);
        win::ended_for_test(&w, 0);
        assert_eq!(w.load(Ordering::Acquire), 0);
        // Turned off and on again while it was ending: the new listener's
        // window stays marked.
        let w = AtomicIsize::new(700);
        win::ended_for_test(&w, 500);
        assert_eq!(w.load(Ordering::Acquire), 700);
        // The same while the new one is still starting.
        let w = AtomicIsize::new(-1);
        win::ended_for_test(&w, 500);
        assert_eq!(w.load(Ordering::Acquire), -1);
    }

    #[test]
    fn newest_first_none_twice_and_only_so_many() {
        let mut h = History::default();
        for i in 0..KEPT + 5 {
            h.push(format!("text {i}"));
        }
        assert_eq!(h.items.len(), KEPT);
        assert_eq!(h.items[0], format!("text {}", KEPT + 4));
        // Copying a kept one again moves it to the top.
        h.push("text 10".into());
        assert_eq!(h.items[0], "text 10");
        assert_eq!(h.items.iter().filter(|t| *t == "text 10").count(), 1);
        assert_eq!(h.items.len(), KEPT);
        // Blank copies are not kept.
        h.push("  \r\n\t".into());
        h.push(String::new());
        assert_eq!(h.items[0], "text 10");
        h.remove(0);
        assert_ne!(h.items[0], "text 10");
        h.remove(999);
    }

    #[test]
    fn a_row_shows_one_short_line() {
        assert_eq!(preview("  hello\r\n   world  ", 40), "hello world");
        assert_eq!(preview("abcdefgh", 5), "abcde…");
        assert_eq!(preview("مرحبا بالعالم", 7), "مرحبا ب…");
        assert_eq!(preview("", 5), "");
    }
}
