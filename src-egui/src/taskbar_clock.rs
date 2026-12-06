//! VANTA's clock on the taskbar (Windows 11): Windows' own clock is made
//! invisible by the engine inside Explorer and given the width VANTA's
//! needs; VANTA's is drawn over it in a small see-through window, one per
//! taskbar. Clicks fall through to Windows' clock underneath, so its
//! calendar opens as always and the window never takes the keyboard.
//!
//! One thread does it all and sleeps between ticks: a new picture only when
//! what the clock says changes (or a flip card is turning).
#![allow(unsafe_code)] // Win32 windows and UI Automation below.

use crate::clock_face::{Clock, Now};
use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

/// What is chosen, kept in VANTA's data folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Saved {
    /// VANTA draws the taskbar's clock.
    pub on: bool,
    pub clock: Clock,
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("taskbar-clock.json"))
}

pub fn load() -> Saved {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Counts every change, so the clock's thread reads the choice again.
static CHANGED: AtomicU32 = AtomicU32::new(0);
static NOW: Mutex<Option<Saved>> = Mutex::new(None);

/// A clock being tried on the taskbar without being chosen, and when the
/// page trying it last said it is still there.
static TRIED: Mutex<Option<(Clock, std::time::Instant)>> = Mutex::new(None);

/// Shows `clock` on the taskbar without saving it (`None`: the chosen one
/// again). Only while VANTA's clock is on. The page that tries it calls
/// [`preview_alive`] while it does; when it stops, the chosen clock comes
/// back by itself.
pub fn preview_show(clock: Option<&Clock>) {
    let mut tried = TRIED.lock_safe();
    let before = tried.take();
    *tried = clock.map(|c| (c.clone(), std::time::Instant::now()));
    if before.map(|(c, _)| c) != clock.cloned() {
        CHANGED.fetch_add(1, Ordering::Relaxed);
        wake();
    }
}

/// A clock is being tried by its page.
fn trying() -> bool {
    TRIED.lock_safe().is_some()
}

/// The clock's thread (0: not started), to wake it from its sleep.
static THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Windows said something that may have moved the taskbar or its buttons.
static MOVED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Wakes the clock's thread now, whatever it was waiting for.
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

/// How long the clock's thread sleeps when nothing is moving: to the next
/// second with the seconds showing, to the next minute without.
fn until_next(seconds: bool, unix_ms: i64) -> std::time::Duration {
    let unit = if seconds { 1000 } else { 60_000 };
    std::time::Duration::from_millis((unit - unix_ms.rem_euclid(unit)) as u64 + 15)
}

/// The page trying a clock is still showing.
pub fn preview_alive() {
    if let Some((_, seen)) = TRIED.lock_safe().as_mut() {
        *seen = std::time::Instant::now();
    }
}

/// What the clock's thread draws: the chosen clock, or the one being
/// tried.
fn showing() -> Saved {
    let mut saved = current();
    let mut tried = TRIED.lock_safe();
    match tried.as_ref() {
        Some((_, seen)) if seen.elapsed() > std::time::Duration::from_millis(1200) => {
            // The page that tried it is gone.
            *tried = None;
        }
        Some((clock, _)) if saved.on => saved.clock = clock.clone(),
        _ => {}
    }
    saved
}

/// What is chosen now.
pub fn current() -> Saved {
    NOW.lock_safe().get_or_insert_with(load).clone()
}

/// Saves the choice and shows it at once.
pub fn set(saved: &Saved) {
    if let Some(p) = path() {
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec_pretty(saved) {
            let _ = std::fs::write(p, b);
        }
    }
    *NOW.lock_safe() = Some(saved.clone());
    *TRIED.lock_safe() = None;
    CHANGED.fetch_add(1, Ordering::Relaxed);
    wake();
    start();
}

/// Which end of the taskbar the clock was last found at: 0 not seen yet,
/// 1 the left (a right-to-left Windows), 2 the right.
static SIDE: AtomicU8 = AtomicU8::new(0);

/// `clock` as it comes out on this PC's taskbar right now, `scale` pixels
/// to the point, and whether the taskbar is light: for the pictures the
/// choices are shown with.
pub fn preview(clock: &Clock, scale: f32) -> Option<(image::RgbaImage, bool)> {
    let now = now();
    drawn(clock, scale, |s| {
        Some(crate::clock_face::face(clock, &now, s, None))
    })
}

/// The weather alone in `style`, as it would stand beside `clock`: with the
/// reading there is, or a fair day when there is none yet.
pub fn preview_weather(
    clock: &Clock,
    style: crate::weather::Style,
    scale: f32,
) -> Option<(image::RgbaImage, bool)> {
    let w = crate::weather::current();
    let r = crate::weather::reading().unwrap_or(crate::weather::Reading {
        at: 0,
        celsius: 24.0,
        code: 2,
        day: true,
        latitude: 0.0,
        longitude: 0.0,
    });
    drawn(clock, scale, |s| {
        let ink = if s.light_taskbar {
            [24, 24, 28]
        } else {
            [255, 255, 255]
        };
        crate::weather::face(style, w.fahrenheit, &r, s, clock.size, ink)
    })
}

/// A drawing made for this PC's taskbar as it is now, as a picture, and
/// whether the taskbar is light.
fn drawn(
    clock: &Clock,
    scale: f32,
    face: impl FnOnce(&crate::clock_face::Setting) -> Option<crate::clock_face::Face>,
) -> Option<(image::RgbaImage, bool)> {
    use crate::clock_face::{Setting, Type};
    let families = clock.font.families();
    let measure = |text: &str, t: Type| crate::clock_draw::measure(families, text, t);
    #[cfg(windows)]
    let light = win::light_taskbar();
    #[cfg(not(windows))]
    let light = false;
    let setting = Setting {
        arabic: crate::i18n::is_arabic(),
        at_left: match SIDE.load(Ordering::Relaxed) {
            0 => crate::i18n::is_arabic(),
            side => side == 1,
        },
        light_taskbar: light,
        families,
        measure: &measure,
    };
    let face = face(&setting)?;
    crate::clock_draw::picture(&face, scale).map(|p| (p, light))
}

/// Has the clock's thread look at everything again now (what stands beside
/// the clock changed).
pub fn nudge() {
    CHANGED.fetch_add(1, Ordering::Relaxed);
    wake();
}

/// The weather's drawing for the clock as it is set, when it shows.
fn weather_face(c: &Clock, s: &crate::clock_face::Setting) -> Option<crate::clock_face::Face> {
    let w = crate::weather::current();
    let r = crate::weather::reading()?;
    let ink = if s.light_taskbar {
        [24, 24, 28]
    } else {
        [255, 255, 255]
    };
    crate::weather::face(w.style, w.fahrenheit, &r, s, c.size, ink)
}

/// Windows' own clock back ("Reset everything").
pub fn reset() {
    let saved = current();
    if saved.on {
        set(&Saved { on: false, ..saved });
    }
}

/// On VANTA's start, and whenever the clock is turned on: its thread, once.
pub fn start() {
    #[cfg(windows)]
    {
        static STARTED: std::sync::Once = std::sync::Once::new();
        if !current().on || !crate::tweaks::is_windows_11() {
            return;
        }
        STARTED.call_once(|| {
            let _ = std::thread::Builder::new()
                .name("taskbar-clock".into())
                .spawn(win::run);
        });
    }
}

/// The moment, in the user's own time, with the Hijri day when Windows
/// knows it.
pub fn now() -> Now {
    use chrono::{Datelike, Timelike};
    let t = chrono::Local::now();
    Now {
        hour: t.hour(),
        minute: t.minute(),
        second: t.second(),
        weekday: t.weekday().num_days_from_monday(),
        day: t.day(),
        month: t.month(),
        year: t.year(),
        hijri: hijri(t.year(), t.month(), t.day()),
    }
}

/// Day, month and year out of "25/6/1448", whatever digits it is written
/// in; `None` when it isn't a Hijri date.
fn parse_hijri(text: &str) -> Option<(u32, u32, i32)> {
    let plain: String = text
        .chars()
        .filter_map(|c| match c {
            '/' => Some('/'),
            c => c
                .to_digit(10)
                .or_else(|| {
                    // Arabic-Indic digits.
                    ('\u{0660}'..='\u{0669}')
                        .contains(&c)
                        .then(|| c as u32 - 0x0660)
                })
                .and_then(|d| char::from_digit(d, 10)),
        })
        .collect();
    let mut parts = plain.split('/');
    let day: u32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let year: i32 = parts.next()?.parse().ok()?;
    ((1..=30).contains(&day) && (1..=12).contains(&month) && (1300..1700).contains(&year))
        .then_some((day, month, year))
}

/// The Hijri (Umm al-Qura) day of a Gregorian one, asked of Windows once a
/// day.
fn hijri(year: i32, month: u32, day: u32) -> Option<(u32, u32, i32)> {
    type Day = (i32, u32, u32);
    type Hijri = Option<(u32, u32, i32)>;
    static KEPT: Mutex<Option<(Day, Hijri)>> = Mutex::new(None);
    let mut kept = KEPT.lock_safe();
    if let Some((of, value)) = *kept {
        if of == (year, month, day) {
            return value;
        }
    }
    #[cfg(windows)]
    let value = win::hijri_text(year, month, day).and_then(|t| parse_hijri(&t));
    #[cfg(not(windows))]
    let value = None;
    *kept = Some(((year, month, day), value));
    value
}

/// Whether a tray button's spoken name carries a time ("Clock 10:48 PM…"),
/// in any digits: that is how the clock is told from its neighbours.
fn says_a_time(name: &str) -> bool {
    let c: Vec<char> = name.chars().collect();
    c.windows(4).any(|w| {
        w[0].is_numeric()
            && matches!(w[1], ':' | '.' | '\u{066B}')
            && w[2].is_numeric()
            && w[3].is_numeric()
    })
}

#[cfg(windows)]
mod win {
    use super::{says_a_time, CHANGED};
    use crate::clock_draw;
    use crate::clock_face::{self, Flip, Setting, Style, Type};
    use std::sync::atomic::Ordering;
    use std::time::{Duration, Instant};
    use windows::core::{w, PCWSTR};
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Globalization::{GetDateFormatEx, ENUM_DATE_FORMATS_FLAGS};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, TreeScope_Descendants};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// The Hijri date of a day as Windows writes it for Saudi Arabia
    /// ("d/M/yyyy" in the Umm al-Qura calendar).
    pub(super) fn hijri_text(year: i32, month: u32, day: u32) -> Option<String> {
        let date = windows::Win32::Foundation::SYSTEMTIME {
            wYear: year as u16,
            wMonth: month as u16,
            wDay: day as u16,
            ..Default::default()
        };
        let mut buf = [0u16; 64];
        // SAFETY: the locale and format are NUL-terminated literals, `date`
        // and `buf` are live for the call.
        let n = unsafe {
            GetDateFormatEx(
                w!("ar-SA"),
                ENUM_DATE_FORMATS_FLAGS(0),
                Some(&date),
                w!("d/M/yyyy"),
                Some(&mut buf),
                PCWSTR::null(),
            )
        };
        (n > 1).then(|| String::from_utf16_lossy(&buf[..(n as usize - 1)]))
    }

    /// One taskbar and the clock drawn over it.
    struct Bar {
        taskbar: HWND,
        window: HWND,
        /// Windows' clock button, in screen pixels.
        button: Option<RECT>,
        /// Where the taskbar was when `button` was read.
        bar_at: RECT,
        shown: bool,
        /// What the window shows now (nothing is drawn twice).
        drawn: String,
        placed: Option<(i32, i32, i32, i32)>,
    }

    unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // Never the active window, never in the way of a click.
        if m == WM_MOUSEACTIVATE {
            return LRESULT(MA_NOACTIVATE as isize);
        }
        if m == WM_NCHITTEST {
            return LRESULT(HTTRANSPARENT as isize);
        }
        // SAFETY: the default handling of a message for this window.
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    const CLASS: PCWSTR = w!("VantaTaskbarClock");

    fn make_window() -> Option<HWND> {
        // SAFETY: plain window creation on this thread; the class is
        // registered once (a second registration fails harmlessly).
        unsafe {
            let module = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: module.into(),
                lpszClassName: CLASS,
                ..Default::default()
            };
            RegisterClassExW(&class);
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TOPMOST,
                CLASS,
                w!("VANTA clock"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(module.into()),
                None,
            )
            .ok()
        }
    }

    /// Every taskbar: the main one, then each other screen's.
    fn taskbars() -> Vec<HWND> {
        let mut out = Vec::new();
        // SAFETY: window lookups by class name.
        unsafe {
            if let Ok(h) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) {
                out.push(h);
            }
            let mut after: Option<HWND> = None;
            while let Ok(h) =
                FindWindowExW(None, after, w!("Shell_SecondaryTrayWnd"), PCWSTR::null())
            {
                out.push(h);
                after = Some(h);
                if out.len() > 16 {
                    break;
                }
            }
        }
        out
    }

    fn rect_of(h: HWND) -> RECT {
        let mut r = RECT::default();
        // SAFETY: `r` is a live out-param.
        unsafe {
            let _ = GetWindowRect(h, &mut r);
        }
        r
    }

    /// Windows' clock button on a taskbar, in screen pixels.
    fn clock_button(uia: &IUIAutomation, taskbar: HWND) -> Option<RECT> {
        // SAFETY: COM calls on this thread's own UI Automation object.
        unsafe {
            let root = uia.ElementFromHandle(taskbar).ok()?;
            let cond = uia.CreateTrueCondition().ok()?;
            let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
            let mut fallback = None;
            for i in 0..all.Length().ok()? {
                let Ok(e) = all.GetElement(i) else {
                    continue;
                };
                let class = e
                    .CurrentClassName()
                    .map(|b| b.to_string())
                    .unwrap_or_default();
                if !class.contains("OmniButton") {
                    continue;
                }
                let Ok(r) = e.CurrentBoundingRectangle() else {
                    continue;
                };
                let name = e.CurrentName().map(|b| b.to_string()).unwrap_or_default();
                if says_a_time(&name) {
                    return Some(r);
                }
                if class.ends_with("Left") {
                    fallback = Some(r);
                }
            }
            fallback
        }
    }

    /// The taskbar is on its screen (not slid away by auto-hide).
    fn on_screen(taskbar: HWND, at: &RECT) -> bool {
        // SAFETY: plain reads about a window and its monitor.
        unsafe {
            if !IsWindowVisible(taskbar).as_bool() {
                return false;
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(
                MonitorFromWindow(taskbar, MONITOR_DEFAULTTONEAREST),
                &mut mi,
            )
            .as_bool()
            {
                return true;
            }
            let m = mi.rcMonitor;
            at.top >= m.top - 2
                && at.bottom <= m.bottom + 2
                && at.left >= m.left - 2
                && at.right <= m.right + 2
        }
    }

    fn hide(bar: &mut Bar) {
        if bar.shown {
            // SAFETY: hides this thread's own window.
            unsafe {
                let _ = ShowWindow(bar.window, SW_HIDE);
            }
            bar.shown = false;
        }
    }

    pub(super) fn light_taskbar() -> bool {
        use winreg::enums::HKEY_CURRENT_USER;
        winreg::RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
            .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
            .is_ok_and(|v| v == 1)
    }

    const FLIP_TIME: Duration = Duration::from_millis(320);
    /// A sleep with no end: only a message wakes the thread.
    const FOREVER: Duration = Duration::from_millis(u32::MAX as u64);

    /// Windows itself hides the taskbar until the pointer reaches it.
    fn taskbar_hides_itself() -> bool {
        use windows::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, APPBARDATA};
        let mut data = APPBARDATA {
            cbSize: std::mem::size_of::<APPBARDATA>() as u32,
            ..Default::default()
        };
        // SAFETY: a query with a structure of the stated size.
        (unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } & 1) != 0
    }

    /// A picture for a see-through window: width, height, pixels.
    type Layer = (u32, u32, Vec<u8>);

    /// Two pictures as one, `left` then `right`, as tall as the taller.
    pub(super) fn side_by_side(left: &Layer, right: &Layer) -> Layer {
        let (w, h) = (left.0 + right.0, left.1.max(right.1));
        let mut out = vec![0u8; (w * h * 4) as usize];
        for (part, at) in [(left, 0), (right, left.0)] {
            let (pw, ph, pixels) = part;
            for row in 0..*ph {
                let from = (row * pw * 4) as usize;
                let to = ((row * w + at) * 4) as usize;
                let n = (pw * 4) as usize;
                if let (Some(src), Some(dst)) =
                    (pixels.get(from..from + n), out.get_mut(to..to + n))
                {
                    dst.copy_from_slice(src);
                }
            }
        }
        (w, h, out)
    }

    pub(super) fn run() {
        // SAFETY: COM for this thread, for its whole life.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        // SAFETY: plain COM creation on this thread.
        let uia: Option<IUIAutomation> =
            unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }.ok();
        let mut bars: Vec<Bar> = Vec::new();
        let mut seen = u32::MAX;
        let mut saved = super::showing();
        let mut cover: Option<u32> = None;
        let mut located = Instant::now() - Duration::from_secs(60);
        let mut looked = Instant::now() - Duration::from_secs(60);
        // Until this moment the buttons are read often: the taskbar is
        // still making room.
        let mut settling = Instant::now() + Duration::from_secs(8);
        // The screen a full-screen window in front fills, if any.
        let mut fullscreen: Option<[i32; 4]> = None;
        let mut light = light_taskbar();
        let mut cards: Vec<String> = Vec::new();
        let mut flip: Option<(Vec<String>, Instant)> = None;
        let mut weather_made: Option<(String, Layer)> = None;
        let mut front_before = 0isize;
        let mut raised = Instant::now();
        // The taskbar slides (Windows hides it, or VANTA does when a window
        // fills the screen): the clock has to follow it, by looking often.
        let mut slides = false;
        // What wakes this thread from its sleep: another window in front
        // or one filling the screen, Explorer making its taskbar again, a
        // setting of Windows changing (the taskbar's size, side or colour).
        // SAFETY: no arguments.
        super::THREAD.store(
            unsafe { windows::Win32::System::Threading::GetCurrentThreadId() },
            Ordering::Relaxed,
        );
        crate::hub::on_window_change(super::wake);
        crate::hub::on_news(|_| {
            super::MOVED.store(true, Ordering::Relaxed);
            super::wake();
        });
        loop {
            if super::MOVED.swap(false, Ordering::Relaxed) {
                located = Instant::now() - Duration::from_secs(60);
                settling = Instant::now() + Duration::from_secs(8);
            }
            let change = CHANGED.load(Ordering::Relaxed);
            // The chosen clock, or one being tried (which goes away by
            // itself when its page does).
            let latest = super::showing();
            if change != seen || latest != saved {
                seen = change;
                saved = latest;
                settling = Instant::now() + Duration::from_secs(8);
                cards.clear();
                flip = None;
                for bar in &mut bars {
                    bar.drawn.clear();
                }
            }
            let allowed = crate::shell_guard::allowed().is_ok();
            if !saved.on || !allowed {
                for bar in &mut bars {
                    hide(bar);
                }
                if cover.take().is_some() {
                    crate::shell_mods::cover_clock(None);
                }
                // Off: asleep until it is turned on.
                crate::layered::rest(FOREVER);
                continue;
            }

            // ── What the clock says now ──────────────────────────────────
            let now = super::now();
            let c = &saved.clock;
            let families = if c.font == clock_face::Font::Thmanyah && !clock_draw::has_thmanyah() {
                clock_face::Font::Geometric.families()
            } else {
                c.font.families()
            };
            let measure = |text: &str, t: Type| clock_draw::measure(families, text, t);
            if c.style == Style::Flip {
                let parts = clock_face::flip_parts(c, &now);
                if !cards.is_empty() && cards != parts {
                    flip = Some((cards.clone(), Instant::now()));
                }
                cards = parts;
            }
            let turning = flip.as_ref().and_then(|(from, since)| {
                let p = since.elapsed().as_secs_f32() / FLIP_TIME.as_secs_f32();
                (p < 1.0).then(|| Flip {
                    from: from.clone(),
                    // Eased: quick away, soft landing.
                    progress: 1.0 - (1.0 - p).powi(2),
                })
            });
            if turning.is_none() {
                flip = None;
            }

            // ── Where the taskbars and their clocks are ──────────────────
            if looked.elapsed() >= Duration::from_millis(240) {
                looked = Instant::now();
                fullscreen = crate::game_window::foreground_fullscreen_screen();
                let live = taskbars();
                bars.retain_mut(|b| {
                    let keep = live.contains(&b.taskbar);
                    if !keep {
                        // SAFETY: destroys this thread's own window.
                        unsafe {
                            let _ = DestroyWindow(b.window);
                        }
                    }
                    keep
                });
                for t in live {
                    if !bars.iter().any(|b| b.taskbar == t) {
                        if let Some(window) = make_window() {
                            bars.push(Bar {
                                taskbar: t,
                                window,
                                button: None,
                                bar_at: RECT::default(),
                                shown: false,
                                drawn: String::new(),
                                placed: None,
                            });
                            located = Instant::now() - Duration::from_secs(60);
                        }
                    }
                }
            }
            let every = if Instant::now() < settling {
                Duration::from_millis(300)
            } else {
                // Reading the buttons costs Explorer and VANTA some work,
                // and the clock keeps its corner: a look now and then is
                // enough once it has settled (a taskbar that changes size
                // is read at once, below).
                Duration::from_secs(30)
            };
            if located.elapsed() >= every {
                located = Instant::now();
                slides = taskbar_hides_itself() || crate::taskbar_extras::hides_when_filled();
                light = light_taskbar();
                if let Some(uia) = &uia {
                    for bar in &mut bars {
                        bar.button = clock_button(uia, bar.taskbar);
                        bar.bar_at = rect_of(bar.taskbar);
                    }
                }
            }

            // ── Draw and place ───────────────────────────────────────────
            // SAFETY: no arguments.
            let front = unsafe { GetForegroundWindow() }.0 as isize;
            let raise = front != front_before || raised.elapsed() >= Duration::from_secs(2);
            if raise {
                front_before = front;
                raised = Instant::now();
            }
            let mut wanted_cover = None;
            let mut made: Option<(String, Layer)> = None;
            for bar in &mut bars {
                let Some(button) = bar.button else {
                    hide(bar);
                    continue;
                };
                let at = rect_of(bar.taskbar);
                // The taskbar moved since its button was read (auto-hide
                // sliding): the clock moves with it.
                let (dx, dy) = (at.left - bar.bar_at.left, at.top - bar.bar_at.top);
                let size = |r: &RECT| (r.right - r.left, r.bottom - r.top);
                if size(&at) != size(&bar.bar_at) && located.elapsed() >= Duration::from_millis(300)
                {
                    // Another size (a new resolution or scale): its buttons
                    // are elsewhere now.
                    located = Instant::now() - Duration::from_secs(60);
                }
                let button = RECT {
                    left: button.left + dx,
                    right: button.right + dx,
                    top: button.top + dy,
                    bottom: button.bottom + dy,
                };
                let at_left = (button.left + button.right) / 2 < (at.left + at.right) / 2;
                super::SIDE.store(if at_left { 1 } else { 2 }, Ordering::Relaxed);
                let setting = Setting {
                    arabic: crate::i18n::is_arabic(),
                    at_left,
                    light_taskbar: light,
                    families,
                    measure: &measure,
                };
                let face = clock_face::face(c, &now, &setting, turning.as_ref());
                let weather = super::weather_face(c, &setting);
                let weather_width = weather.as_ref().map_or(0.0, |f| f.width);
                wanted_cover = Some((face.width.ceil() + weather_width.ceil()) as u32);
                // SAFETY: a plain read about a window.
                let dpi = unsafe { GetDpiForWindow(bar.taskbar) }.max(96) as f32;
                let scale = dpi / 96.0;
                let (w, h) = (
                    (face.width * scale).ceil() as i32 + (weather_width * scale).ceil() as i32,
                    (face.height * scale).ceil() as i32,
                );
                // Windows' clock has made room (the engine's rule is in):
                // only then is VANTA's shown, never on top of neighbours.
                let room = button.right - button.left >= w - 3;
                // A game or a video fills this taskbar's screen.
                let covered = fullscreen.is_some_and(|s| {
                    let (cx, cy) = ((at.left + at.right) / 2, (at.top + at.bottom) / 2);
                    cx >= s[0] && cx < s[2] && cy >= s[1] && cy < s[3]
                });
                if !room || covered || !on_screen(bar.taskbar, &at) {
                    hide(bar);
                    continue;
                }
                let x = if at_left {
                    button.left
                } else {
                    button.right - w
                };
                let y = button.top + ((button.bottom - button.top) - h) / 2;
                let key = format!(
                    "{}|{}|{scale}|{at_left}",
                    face.body,
                    weather.as_ref().map_or("", |f| f.body.as_str())
                );
                if key != bar.drawn || bar.placed != Some((x, y, w, h)) {
                    // Taskbars that show the same thing share one picture.
                    if made.as_ref().is_none_or(|(of, _)| *of != key) {
                        // The weather's picture is kept: the clock's alone
                        // is made again as it changes (a card that turns
                        // is thirty of them a second).
                        let beside = weather.as_ref().and_then(|f| {
                            let of = format!("{}|{scale}", f.body);
                            if weather_made.as_ref().is_none_or(|(k, _)| *k != of) {
                                weather_made = clock_draw::layer(f, scale).map(|l| (of, l));
                            }
                            weather_made.as_ref().map(|(_, l)| l)
                        });
                        made = clock_draw::layer(&face, scale).map(|clock| {
                            let both = match beside {
                                // The clock keeps the taskbar's corner.
                                Some(w) if at_left => side_by_side(&clock, w),
                                Some(w) => side_by_side(w, &clock),
                                None => clock,
                            };
                            (key.clone(), both)
                        });
                    }
                    if let Some((_, (pw, ph, pixels))) = &made {
                        crate::layered::paint(bar.window, x, y, *pw, *ph, pixels, 255);
                        bar.drawn = key;
                        bar.placed = Some((x, y, w, h));
                    }
                }
                // Above the taskbar, which comes forward whenever it is
                // clicked: put there when the window in front changes, and
                // now and then, not at every tick (it isn't free).
                if bar.shown && !raise {
                    continue;
                }
                // SAFETY: z-order and visibility of this thread's window.
                unsafe {
                    crate::counters::count("windows: window placed");
                    let _ = SetWindowPos(
                        bar.window,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
                bar.shown = true;
            }
            if let Some(width) = wanted_cover {
                if cover != Some(width) {
                    cover = Some(width);
                    crate::shell_mods::cover_clock(cover);
                    settling = Instant::now() + Duration::from_secs(8);
                }
            }

            // ── Sleep until there is something new to show ───────────────
            let wait = if turning.is_some() {
                // Thirty pictures a second: smooth for a card that turns in
                // a third of one. With the seconds showing a card turns
                // every second, on every taskbar: twenty, to stay light.
                Duration::from_millis(if saved.clock.seconds { 50 } else { 33 })
            } else if Instant::now() < settling || slides || super::trying() {
                let ms = chrono::Local::now().timestamp_subsec_millis() as u64;
                // The taskbar is still making room, slides, or a clock is
                // being tried: the next second, but never longer than the
                // next look at the taskbars.
                Duration::from_millis((1000 - ms.min(999)).min(250))
            } else if crate::hub::front().game {
                // A game is in front: nothing is drawn until it leaves.
                FOREVER
            } else {
                // At rest: until the clock's next change. Anything else
                // that matters wakes this thread (see above).
                super::until_next(saved.clock.seconds, chrono::Local::now().timestamp_millis())
            };
            crate::layered::rest(wait);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_is_the_tray_button_whose_name_says_a_time() {
        assert!(says_a_time("Clock 10:48 PM  5/12/2026"));
        assert!(says_a_time("الساعة 10:48 م ‏5/‏12/‏2026"));
        assert!(says_a_time("الساعة ١٠:٤٨ م"));
        assert!(says_a_time("Uhr 22.48"));
        assert!(!says_a_time("Notifications, do not disturb"));
        assert!(!says_a_time("Speakers: 45%"));
        assert!(!says_a_time(""));
    }

    #[test]
    #[cfg(windows)]
    fn two_pictures_stand_side_by_side() {
        let left = (1, 2, vec![1, 1, 1, 1, 2, 2, 2, 2]);
        let right = (2, 1, vec![3, 3, 3, 3, 4, 4, 4, 4]);
        let (w, h, px) = win::side_by_side(&left, &right);
        assert_eq!((w, h), (3, 2));
        assert_eq!(px[..12], [1, 1, 1, 1, 3, 3, 3, 3, 4, 4, 4, 4]);
        // Under the shorter one: nothing.
        assert_eq!(px[12..], [2, 2, 2, 2, 0, 0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn a_hijri_date_is_read_in_either_digits() {
        assert_eq!(parse_hijri("25/6/1448"), Some((25, 6, 1448)));
        assert_eq!(parse_hijri("٢٥/٦/١٤٤٨"), Some((25, 6, 1448)));
        assert_eq!(
            parse_hijri("\u{200f}25/\u{200f}6/\u{200f}1448"),
            Some((25, 6, 1448))
        );
        // Windows answered in the Gregorian calendar: not a Hijri date.
        assert_eq!(parse_hijri("5/12/2026"), None);
        assert_eq!(parse_hijri("nonsense"), None);
    }

    #[test]
    fn a_choice_from_an_older_version_still_reads() {
        let saved: Saved = serde_json::from_str(r#"{"on":true,"clock":{"style":"Flip"}}"#).unwrap();
        assert!(saved.on);
        assert_eq!(saved.clock.style, crate::clock_face::Style::Flip);
        assert!(
            saved.clock.ampm,
            "what the file doesn't say keeps its usual value"
        );
    }
}
