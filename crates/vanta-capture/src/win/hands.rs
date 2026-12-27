//! The mouse's buttons and the keyboard's keys as they are pressed, for what
//! is drawn over a recording of a screen (`05` C6). Windows tells them to a
//! window without a face, on a thread of its own, only while there is one
//! of these; nothing of them is kept but what is on the picture.

use super::{clock, fail, Bell};
use crate::over::Keys;
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::Input::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What was pressed.
#[derive(Default)]
pub struct Seen {
    /// Where the mouse was pressed lately, on the desktop, and when.
    pub clicks: Vec<(i64, i32, i32)>,
    pub keys: Keys,
    /// How often something was pressed.
    pub count: u64,
}

pub struct Hands {
    seen: Arc<Mutex<Seen>>,
    thread: u32,
    join: Option<JoinHandle<()>>,
}

impl Drop for Hands {
    fn drop(&mut self) {
        let Some(join) = self.join.take() else {
            return;
        };
        // SAFETY: a message to our own thread, which has a queue.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
        let _ = join.join();
    }
}

fn lock(seen: &Mutex<Seen>) -> MutexGuard<'_, Seen> {
    seen.lock().unwrap_or_else(|e| e.into_inner())
}

impl Hands {
    /// Follows the mouse's buttons, the keys, or both; `bell` rings for
    /// each.
    pub fn open(clicks: bool, keys: bool, bell: &Arc<Bell>) -> Result<Self> {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (own, bell) = (Arc::clone(&seen), Arc::clone(bell));
        let (ready, is_ready) = mpsc::channel();
        let join = std::thread::spawn(move || follow(clicks, keys, &own, &bell, &ready));
        let thread = is_ready
            .recv()
            .unwrap_or_else(|_| Err(fail("nothing listens to the keys")))?;
        Ok(Self {
            seen,
            thread,
            join: Some(join),
        })
    }

    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        lock(&self.seen)
    }

    /// Tests: this was pressed, and nobody is listened to.
    #[cfg(test)]
    pub fn still(seen: Seen) -> Self {
        Self {
            seen: Arc::new(Mutex::new(seen)),
            thread: 0,
            join: None,
        }
    }
}

/// The mouse and the keyboard, as Windows counts devices.
const PAGE: u16 = 1;
const MOUSE: u16 = 2;
const KEYBOARD: u16 = 6;

fn follow(
    clicks: bool,
    keys: bool,
    seen: &Mutex<Seen>,
    bell: &Bell,
    ready: &mpsc::Sender<Result<u32>>,
) {
    let wanted = [(clicks, MOUSE), (keys, KEYBOARD)];
    let wanted = wanted.into_iter().filter(|w| w.0).map(|w| w.1);
    let devices = |window: HWND, flags| -> Vec<RAWINPUTDEVICE> {
        let one = |usage| RAWINPUTDEVICE {
            usUsagePage: PAGE,
            usUsage: usage,
            dwFlags: flags,
            hwndTarget: window,
        };
        wanted.clone().map(one).collect()
    };
    let size = size_of::<RAWINPUTDEVICE>() as u32;
    // SAFETY: a window of this thread, gone with it; Windows is told where
    // to send what is pressed, and to stop, before that.
    unsafe {
        let made = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        );
        let begun = made.and_then(|window| {
            // Whichever program is in front.
            RegisterRawInputDevices(&devices(window, RIDEV_INPUTSINK), size)?;
            Ok(window)
        });
        let window = match begun {
            Ok(window) => window,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let _ = ready.send(Ok(GetCurrentThreadId()));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            if message.message == WM_INPUT {
                if let Some(raw) = read(HRAWINPUT(message.lParam.0 as *mut _)) {
                    let mut at = POINT::default();
                    let _ = GetCursorPos(&mut at);
                    if take(&raw, (at.x, at.y), clock::now(), &mut lock(seen)) {
                        bell.ring();
                    }
                }
            }
            DispatchMessageW(&message);
        }
        let _ = RegisterRawInputDevices(&devices(HWND::default(), RIDEV_REMOVE), size);
        let _ = DestroyWindow(window);
    }
}

fn read(input: HRAWINPUT) -> Option<RAWINPUT> {
    let mut raw = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    // SAFETY: as many bytes as there is room for.
    let got = unsafe {
        GetRawInputData(
            input,
            RID_INPUT,
            Some(std::ptr::from_mut(&mut raw).cast()),
            &mut size,
            size_of::<RAWINPUTHEADER>() as u32,
        )
    };
    (got != u32::MAX && got > 0).then_some(raw)
}

/// Clicks that are remembered: more than there are rings at once.
const CLICKS: usize = 8;

/// What was pressed, with the pointer `at` this place; `true`: it is news.
fn take(raw: &RAWINPUT, at: (i32, i32), now: i64, seen: &mut Seen) -> bool {
    // SAFETY: the header says which of them it is.
    unsafe {
        if raw.header.dwType == RIM_TYPEMOUSE.0 {
            let down = RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN;
            let down = (down | RI_MOUSE_MIDDLE_BUTTON_DOWN) as u16;
            if raw.data.mouse.Anonymous.Anonymous.usButtonFlags & down == 0 {
                return false;
            }
            if seen.clicks.len() >= CLICKS {
                seen.clicks.remove(0);
            }
            seen.clicks.push((now, at.0, at.1));
        } else if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
            let key = raw.data.keyboard;
            let up = u32::from(key.Flags) & RI_KEY_BREAK != 0;
            if !up {
                let held = |key: u16| GetAsyncKeyState(key.into()) < 0;
                seen.keys.let_go(held, now);
            }
            seen.keys.press(key.VKey, !up, now);
        } else {
            return false;
        }
    }
    seen.count += 1;
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mouse(buttons: u32) -> RAWINPUT {
        let mut raw = RAWINPUT::default();
        raw.header.dwType = RIM_TYPEMOUSE.0;
        raw.data.mouse.Anonymous.Anonymous.usButtonFlags = buttons as u16;
        raw
    }

    fn key(code: u16, up: bool) -> RAWINPUT {
        let mut raw = RAWINPUT::default();
        raw.header.dwType = RIM_TYPEKEYBOARD.0;
        raw.data.keyboard = RAWKEYBOARD {
            VKey: code,
            Flags: if up { RI_KEY_BREAK as u16 } else { 0 },
            ..RAWKEYBOARD::default()
        };
        raw
    }

    #[test]
    fn a_button_pressed_is_a_click_and_a_move_is_nothing() {
        let mut seen = Seen::default();
        assert!(!take(&mouse(0), (5, 5), 1, &mut seen));
        assert!(take(
            &mouse(RI_MOUSE_LEFT_BUTTON_DOWN),
            (7, -9),
            2,
            &mut seen
        ));
        assert!(!take(&mouse(RI_MOUSE_LEFT_BUTTON_UP), (7, 9), 3, &mut seen));
        assert!(take(
            &mouse(RI_MOUSE_RIGHT_BUTTON_DOWN),
            (1, 2),
            4,
            &mut seen
        ));
        assert_eq!(seen.clicks, [(2, 7, -9), (4, 1, 2)]);
        for n in 0..20 {
            take(&mouse(RI_MOUSE_MIDDLE_BUTTON_DOWN), (n, n), 5, &mut seen);
        }
        assert_eq!(seen.clicks.len(), CLICKS);
    }

    #[test]
    fn a_key_pressed_is_shown() {
        let mut seen = Seen::default();
        let now = 1_000_000_000;
        for raw in [key(0x11, false), key(0x43, false), key(0x43, true)] {
            assert!(take(&raw, (0, 0), now, &mut seen));
        }
        let (all, _) = seen.keys.seen(now).unwrap();
        assert_eq!(all, [["Ctrl", "C"]]);
    }

    /// Windows takes the window for it and lets it go again; nothing is
    /// pressed here.
    #[test]
    fn it_listens_and_stops() {
        let bell = Arc::new(Bell::new().unwrap());
        for (clicks, keys) in [(true, true), (true, false), (false, true)] {
            let hands = Hands::open(clicks, keys, &bell).unwrap();
            drop(hands);
        }
    }
}
