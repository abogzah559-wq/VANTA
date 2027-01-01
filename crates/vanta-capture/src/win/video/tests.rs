//! What is captured, tried on windows the tests open themselves. No picture
//! of them, or of the screen, is ever written to a file.

use super::*;
use crate::win::qpc_100ns;
use std::sync::atomic::AtomicU32;
use std::sync::mpsc;
use std::time::Instant;
use windows::core::{w, Interface};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoIncrementMTAUsage, CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::HiDpi::{
    SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    DPI_AWARENESS_CONTEXT_UNAWARE,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Ends the tests when the desktop hangs.
#[macro_use]
#[path = "../../../../vanta-ui/tests/common/desktop_guard.rs"]
mod desktop_guard;
guard_from_the_start!(desktop_guard::start);

#[cfg(feature = "game-hook")]
mod inside;

/// The colour a test's window is filled with, as Windows writes it (red in
/// the low byte).
static COLOUR: AtomicU32 = AtomicU32::new(0);

const ORANGE: u32 = 0x00_20_90_F0;
const TEAL: u32 = 0x00_A0_B0_10;

/// One test at a time has a window (they share its colour and the top left
/// of the screen).
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the ordinary answers of a window, with the messages' own
    // arguments.
    unsafe {
        match m {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let brush = CreateSolidBrush(COLORREF(COLOUR.load(Ordering::Relaxed)));
                let mut all = RECT::default();
                let _ = GetClientRect(h, &mut all);
                FillRect(dc, &all, brush);
                let _ = DeleteObject(brush.into());
                let _ = EndPaint(h, &ps);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, wp, lp),
        }
    }
}

/// A window on a thread of its own, closed in the end.
struct Shown {
    handle: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Shown {
    /// `framed`: with a title bar and edges; else bare. It never takes the
    /// focus.
    fn new(framed: bool, colour: u32) -> Self {
        Self::scaled(framed, colour, false)
    }

    /// `by_windows`: a program that knows nothing of scales, as old games
    /// do not: Windows makes its window larger itself.
    fn scaled(framed: bool, colour: u32, by_windows: bool) -> Self {
        COLOUR.store(colour, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: a class and a window of this thread; its messages are
            // served here until it is closed.
            unsafe {
                SetThreadDpiAwarenessContext(if by_windows {
                    DPI_AWARENESS_CONTEXT_UNAWARE
                } else {
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2
                });
                let class = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    lpszClassName: w!("vanta-capture-test"),
                    ..Default::default()
                };
                // Refused the second time: it is there.
                RegisterClassW(&class);
                let style = if framed {
                    WS_OVERLAPPEDWINDOW
                } else {
                    WS_POPUP
                };
                let hwnd = CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
                    w!("vanta-capture-test"),
                    w!("VANTA test"),
                    style,
                    60,
                    60,
                    400,
                    300,
                    None,
                    None,
                    None,
                    None,
                )
                .unwrap();
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                tx.send(hwnd.0 as isize).unwrap();
                let mut m = MSG::default();
                while GetMessageW(&mut m, None, 0, 0).as_bool() {
                    DispatchMessageW(&m);
                }
            }
        });
        Self {
            handle: rx.recv().unwrap(),
            thread: Some(thread),
        }
    }

    fn hwnd(&self) -> HWND {
        HWND(self.handle as *mut _)
    }

    fn paint(&self, colour: u32) {
        COLOUR.store(colour, Ordering::Relaxed);
        // SAFETY: the test's own window.
        let _ = unsafe { InvalidateRect(Some(self.hwnd()), None, false) };
    }

    fn show(&self, on: bool) {
        let how = if on { SW_SHOWNOACTIVATE } else { SW_HIDE };
        // SAFETY: as above.
        let _ = unsafe { ShowWindow(self.hwnd(), how) };
    }

    fn resize(&self, w: i32, h: i32) {
        // SAFETY: as above.
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE;
            SetWindowPos(self.hwnd(), None, 0, 0, w, h, flags).unwrap();
        }
    }

    fn close(&mut self) {
        // SAFETY: as above.
        let _ = unsafe { PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }

    /// Where it is on the screen, once nothing lies over it: other windows
    /// that stay on top may, and what is captured of a screen is what shows.
    fn clear(&self) -> (i32, i32) {
        for (x, y) in [(60, 60), (560, 60), (60, 420), (560, 420), (1000, 240)] {
            // SAFETY: the test's own window; any point may be asked about.
            let free = unsafe {
                let flags = SWP_NOSIZE | SWP_NOACTIVATE;
                SetWindowPos(self.hwnd(), Some(HWND_TOPMOST), x, y, 0, 0, flags).unwrap();
                (0..=4).all(|i| {
                    (0..=4).all(|j| {
                        let p = POINT {
                            x: x + 1 + i * 99,
                            y: y + 1 + j * 74,
                        };
                        WindowFromPoint(p) == self.hwnd()
                    })
                })
            };
            if free {
                return (x, y);
            }
        }
        panic!("something lies over every place tried");
    }

    /// A part of it as a part of the screen.
    fn part(&self, x: i32, y: i32, w: u32, h: u32) -> Source {
        let (left, top) = self.clear();
        Source::Part {
            screen: String::new(),
            area: Area::new(left + x, top + y, w, h),
        }
    }

    fn source(&self, inside: bool) -> Source {
        Source::Window {
            handle: self.handle,
            inside,
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        self.close();
    }
}

/// Set-up of a test's thread. `None` where Windows cannot capture (a
/// session without a screen).
fn ready() -> Option<std::sync::MutexGuard<'static, ()>> {
    let guard = ONE.lock().unwrap_or_else(|e| e.into_inner());
    // SAFETY: this thread's own; asked for before it has windows. Each test
    // is a thread: what Windows loaded for one must not go with it, the next
    // still has its address.
    unsafe {
        let _ = CoIncrementMTAUsage();
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let can = crate::win::wgc::abilities();
    if !can.works || !can.no_border || screens::all().is_err() {
        eprintln!("this Windows cannot capture: nothing to test");
        return None;
    }
    Some(guard)
}

/// As [`ready`], for a test that captures a window: a server hands over its
/// screens and refuses every window.
fn ready_for_windows() -> Option<std::sync::MutexGuard<'static, ()>> {
    if crate::win::server::server() {
        eprintln!("a server captures no window: nothing to test");
        return None;
    }
    ready()
}

fn camera(source: &Source) -> Camera {
    Camera::open(source, false, 60, &Arc::new(Bell::new().unwrap())).unwrap()
}

/// Looks again and again until it is `good`, as long as a busy PC may take.
fn until(c: &mut Camera, mut good: impl FnMut(&Camera) -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        c.look().unwrap();
        if good(c) {
            return true;
        }
        c.wait(100_000).unwrap();
    }
    false
}

/// The pixel at a place of the picture, as `COLOUR`.
fn pixel(c: &Camera, x: u32, y: u32) -> Option<u32> {
    let (texture, area) = c.picture()?;
    let (w, h, px) = crate::win::read_back(&c.device, &c.ctx, texture, area).ok()?;
    if x >= w || y >= h {
        return None;
    }
    let i = (y * w + x) as usize * 4;
    Some(u32::from(px[i + 2]) | u32::from(px[i + 1]) << 8 | u32::from(px[i]) << 16)
}

fn size(c: &Camera) -> (u32, u32) {
    c.picture().map_or((0, 0), |(_, a)| (a.w, a.h))
}

#[test]
fn a_window_is_captured_with_its_frame_or_without() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(true, ORANGE);
    let mut inside = camera(&w.source(true));
    assert!(until(&mut inside, |c| pixel(c, 100, 100) == Some(ORANGE)));
    let mut client = RECT::default();
    // SAFETY: the test's own window.
    unsafe { GetClientRect(w.hwnd(), &mut client).unwrap() };
    let (cw, ch) = (client.right as u32, client.bottom as u32);
    assert_eq!(size(&inside), (cw, ch));
    // Nothing of the title bar and the edges: its top line, first and last
    // columns are the program's (Windows rounds only the lower corners).
    for (x, y) in [(0, 0), (cw - 1, 0), (0, ch / 2), (cw - 1, ch / 2)] {
        assert_eq!(pixel(&inside, x, y), Some(ORANGE), "{x}, {y}");
    }

    let mut whole = camera(&w.source(false));
    assert!(until(&mut whole, |c| c.picture().is_some()));
    let (ww, wh) = size(&whole);
    assert!(ww >= cw && wh > ch + 20, "{ww} x {wh} round {cw} x {ch}");
    // Its title bar is in the picture.
    assert_ne!(pixel(&whole, ww / 2, 5), Some(ORANGE));
    // Its video is as large as it is; a game's as its screen.
    assert_eq!(whole.size, (ww, wh));
    assert_eq!(inside.size, screens::named("").unwrap().size());
}

#[test]
fn a_window_windows_makes_larger_itself_is_captured_whole() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    for framed in [false, true] {
        let w = Shown::scaled(framed, ORANGE, true);
        let mut c = camera(&w.source(true));
        assert!(until(&mut c, |c| pixel(c, 100, 100) == Some(ORANGE)));
        let (cw, ch) = size(&c);
        for (x, y) in [
            (3, 3),
            (cw - 4, 3),
            (cw / 2, ch - 4),
            (3, ch / 2),
            (cw - 4, ch / 2),
        ] {
            assert_eq!(
                pixel(&c, x, y),
                Some(ORANGE),
                "{framed}: {x}, {y} of {cw} x {ch}"
            );
        }
        if !framed {
            assert_eq!(Some((cw, ch)), screens::window_size(w.handle));
        }
    }
}

#[test]
fn a_still_window_hands_nothing_over_and_the_last_change_always_comes() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(false, ORANGE);
    let mut c = camera(&w.source(true));
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
    std::thread::sleep(Duration::from_millis(200));
    let _ = c.look().unwrap();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(c.look().unwrap(), None, "nothing was drawn");
    // Many changes in one frame, then nothing: the last one is seen.
    for i in 0..8 {
        w.paint(i * 0x10_10_10);
    }
    w.paint(TEAL);
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(TEAL)));
}

#[test]
fn a_picture_says_when_it_was_drawn() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(false, ORANGE);
    let mut c = camera(&w.source(true));
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
    std::thread::sleep(Duration::from_millis(100));
    let _ = c.look().unwrap();
    // A look answers with the time of the picture: after it was asked for,
    // before it was had.
    w.paint(TEAL);
    let asked = qpc_100ns();
    let end = Instant::now() + Duration::from_secs(2);
    let drawn = loop {
        if let Some(t) = c.look().unwrap() {
            break t;
        }
        assert!(Instant::now() < end, "no picture");
        c.wait(100_000).unwrap();
    };
    let had = qpc_100ns();
    // The compositor's frame may have begun a moment before.
    assert!(
        drawn > asked - 400_000 && drawn <= had,
        "{asked} {drawn} {had}"
    );
}

#[test]
fn the_older_way_sees_what_the_screen_shows() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(false, ORANGE);
    // Where the test's own window is, and no more of the screen.
    let mut c = camera(&w.part(0, 0, 400, 300));
    let screen = screens::named("").unwrap();
    let old = Duplication::open(
        &c.device,
        &c.ctx,
        screen.output.clone(),
        (screen.rect.left, screen.rect.top),
        false,
    );
    let Ok(old) = old else {
        eprintln!("this session has no desktop duplication: nothing to test");
        return;
    };
    c.eye = Eye::Duplication(old);
    c.start().unwrap();
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
    assert_eq!(size(&c), (400, 300));
    w.paint(TEAL);
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(TEAL)));
    // Paused and gone on with: what changed in between is there.
    c.stop();
    w.paint(ORANGE);
    std::thread::sleep(Duration::from_millis(100));
    c.start().unwrap();
    assert!(until(&mut c, |c| pixel(c, 399, 299) == Some(ORANGE)));
}

#[test]
fn a_window_that_changes_size_is_seen_whole_at_its_new_one() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(false, ORANGE);
    let mut c = camera(&w.source(true));
    assert!(until(&mut c, |c| size(c) == (400, 300)));
    for (sw, sh) in [(640, 200), (150, 420)] {
        w.resize(sw, sh);
        let (sw, sh) = (sw as u32, sh as u32);
        assert!(until(&mut c, |c| size(c) == (sw, sh)
            && pixel(c, sw - 1, sh - 1) == Some(ORANGE)));
    }
}

#[test]
fn a_closed_window_is_said_to_be_gone_and_its_last_picture_stays() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let mut w = Shown::new(false, ORANGE);
    let mut c = camera(&w.source(true));
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
    assert!(!c.gone());
    w.close();
    assert!(until(&mut c, Camera::gone));
    assert_eq!(pixel(&c, 50, 50), Some(ORANGE));
}

/// Windows refuses a window that isn't shown yet, as a game's is for a
/// moment when the recording begins with it.
#[test]
fn a_window_that_is_just_opening_is_waited_for() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let mut w = Shown::new(false, ORANGE);
    w.show(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(150));
            w.show(true);
        });
        let mut c = camera(&w.source(true));
        assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
    });
    // One that is gone is not.
    let source = w.source(true);
    w.close();
    let begun = Instant::now();
    let bell = Arc::new(Bell::new().unwrap());
    assert!(Camera::open(&source, false, 60, &bell).is_err());
    assert!(begun.elapsed() < Duration::from_millis(400));
}

#[test]
fn a_part_of_the_screen_is_that_part_and_the_same_picture_is_known() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(false, ORANGE);
    let mut c = camera(&w.part(40, 40, 200, 150));
    assert!(until(&mut c, |c| pixel(c, 0, 0) == Some(ORANGE)));
    assert_eq!(size(&c), (200, 150));
    assert_eq!(c.size, (200, 150));
    assert_eq!(pixel(&c, 199, 149), Some(ORANGE));
    assert!(!c.same_as_last(), "the first one is new");
    // On a busy PC the graphics card may answer too late once: new, then.
    let known = |c: &mut Camera| (0..20).any(|_| c.same_as_last());
    assert!(known(&mut c), "nothing changed in it");
    w.paint(TEAL);
    assert!(until(&mut c, |c| pixel(c, 0, 0) == Some(TEAL)));
    assert!(!c.same_as_last());
    assert!(known(&mut c));
}

#[test]
fn what_was_there_before_a_key_frame_and_comes_back_is_new() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(false, ORANGE);
    let part = w.part(40, 40, 200, 150);
    let (_requests, inbox) = requests().unwrap();
    let mut c = Camera::open(&part, false, 60, &inbox.bell).unwrap();
    let mut conv = Converter::new(&c.device, &c.ctx, c.size, 60, false).unwrap();
    let mut state = Turn::new(60, 2);
    let stop = AtomicBool::new(false);
    let mut frame = |key: bool| {
        state.key = key;
        let place = state
            .next(
                &mut c,
                &mut conv,
                &inbox,
                &stop,
                &mut |_| {},
                &mut || Ok(()),
            )
            .unwrap()
            .unwrap();
        state.take(place);
        pixel(&c, 0, 0)
    };
    let until = Instant::now() + Duration::from_secs(3);
    while frame(false) != Some(ORANGE) {
        assert!(Instant::now() < until);
    }
    w.paint(TEAL);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(frame(true), Some(TEAL));
    // Not taken for the picture before the key frame, which it looks like.
    w.paint(ORANGE);
    let asked = Instant::now();
    assert_eq!(frame(false), Some(ORANGE));
    assert!(asked.elapsed() < Duration::from_millis(500));
}

#[test]
fn what_is_captured_changes_with_the_same_device() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(false, ORANGE);
    let mut c = camera(&Source::default());
    assert!(until(&mut c, |c| c.picture().is_some()));
    let device = c.device.as_raw();
    c.turn_to(&w.source(true)).unwrap();
    assert!(until(&mut c, |c| size(c) == (400, 300)));
    assert_eq!(c.device.as_raw(), device);
    // Stopped, nothing is held; started again, it is there without a change.
    c.stop();
    assert!(c.picture().is_none());
    c.start().unwrap();
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
}

/// As the default, but nothing made smaller.
fn whole(fps: u32) -> Video {
    Video {
        fps,
        max_height: 0,
        ..Video::default()
    }
}

/// Runs the video side on `source` for `time`, `during` meanwhile; what it
/// encoded and when, and how.
fn recorded(
    source: Source,
    video: Video,
    time: Duration,
    during: impl FnOnce(&Requests),
) -> (Vec<Packet>, Made, Vec<Instant>) {
    // SAFETY: once a run is enough, and more does no harm.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap() };
    let (requests, inbox) = requests().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let side = {
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            // SAFETY: this thread's own.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let opts = VideoOptions {
                source,
                video,
                cursor: false,
                enter: Vec::new(),
            };
            let (mut packets, mut made, mut came) = (Vec::new(), None, Vec::new());
            run(
                &opts,
                &stop,
                &inbox,
                |n| {
                    if let VideoNews::Ready(m) = n {
                        made = Some(m);
                        let _ = tx.send(());
                    }
                },
                |p| {
                    packets.push(p);
                    came.push(Instant::now());
                },
            )
            .unwrap();
            (packets, made.unwrap(), came)
        })
    };
    rx.recv_timeout(Duration::from_secs(10)).expect("it starts");
    let end = Instant::now() + time;
    during(&requests);
    std::thread::sleep(end.saturating_duration_since(Instant::now()));
    stop.store(true, Ordering::Relaxed);
    requests.send(VideoRequest::Wake);
    side.join().unwrap()
}

/// The first picture of a video, decoded by Windows: its rows, BGRA.
fn first_picture(packets: &[Packet], made: &Made) -> Vec<u8> {
    let path = std::env::temp_dir().join(format!("vanta-test-{}.mp4", std::process::id()));
    let video = crate::mp4::VideoParams {
        width: made.size.0,
        height: made.size.1,
        codec: made.codec,
        colour: made.colour,
    };
    let file = std::fs::File::create(&path).unwrap();
    let mut out = crate::mp4::Mp4Writer::new(file, video, &[]).unwrap();
    for p in packets {
        out.write_video(p.time, p.key, &p.data).unwrap();
    }
    drop(out.finish().unwrap());
    // SAFETY: Media Foundation objects made and used here; the buffer is
    // read while it is locked.
    let rows = unsafe {
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 1).unwrap();
        let attrs = attrs.unwrap();
        attrs
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            .unwrap();
        let url = windows::core::HSTRING::from(path.as_os_str());
        let reader = MFCreateSourceReaderFromURL(&url, &attrs).unwrap();
        let kind = MFCreateMediaType().unwrap();
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
        kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).unwrap();
        let first = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        reader.SetCurrentMediaType(first, None, &kind).unwrap();
        let sample = loop {
            let (mut flags, mut sample) = (0, None);
            reader
                .ReadSample(first, 0, None, Some(&mut flags), None, Some(&mut sample))
                .unwrap();
            if let Some(s) = sample {
                break s;
            }
            assert_eq!(flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32, 0);
        };
        let buffer = sample.ConvertToContiguousBuffer().unwrap();
        let (mut at, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut at, None, Some(&mut len)).unwrap();
        let rows = std::slice::from_raw_parts(at, len as usize).to_vec();
        buffer.Unlock().unwrap();
        rows
    };
    let _ = std::fs::remove_file(&path);
    rows
}

/// Keeps painting the window in shades of orange, `rate` a second.
fn play(w: &Shown, rate: f64, time: Duration) {
    let start = Instant::now();
    let mut n = 0u32;
    while start.elapsed() < time {
        n += 1;
        w.paint(ORANGE ^ (n & 1));
        let due = Duration::from_secs_f64(f64::from(n) / rate);
        std::thread::sleep(due.saturating_sub(start.elapsed()));
    }
}

#[test]
fn a_key_frame_comes_by_the_clock_and_not_by_the_count() {
    let mut t = Turn::new(60, 2);
    // Every frame of three seconds, then one a second.
    let keys: Vec<i64> = (0..180)
        .chain((180..).step_by(60).take(5))
        .filter(|n| t.take(*n).1)
        .collect();
    assert_eq!(keys, [0, 120, 240, 360]);
    // One asked for counts too.
    t.key = true;
    assert!(t.take(430).1);
    assert!(!t.take(540).1);
    assert!(t.take(550).1);
}

/// Gives `count` pictures, `fps` a second, to an encoder on the processor
/// that does `what` it must not, as the video side does; what the last one
/// that took over made, and how many did.
fn with_an_unruly_one(what: Unruly, fps: i64, count: i64) -> (Vec<Packet>, usize, Encoder) {
    use super::super::encoder::tests::{misbehave, start};
    use super::super::{on_the_processor, texture};
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    start();
    let (d, c) = on_the_processor();
    let bell = Arc::new(Bell::new().unwrap());
    let plan = Plan {
        video: Video::default().in_software(),
        size: (320, 180),
        fps: 30,
        after: None,
    };
    misbehave(Some(what));
    let mut encoder = Encoder::software(&d, &c, &plan, &bell).unwrap();
    let mut conv = Converter::new(&d, &c, plan.size, plan.fps, false).unwrap();
    let bind = (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32;
    let picture = texture(&d, 320, 180, DXGI_FORMAT_B8G8R8A8_UNORM, bind).unwrap();
    let all = Area::whole(320, 180);
    let (mut turn, mut packets, mut took) = (Turn::new(30, 2), Vec::new(), 0);
    for n in 0..count {
        encoder.hand(&mut |p| packets.push(p)).unwrap();
        let (time, key) = turn.take(n * 30 / fps);
        let mut key = key;
        if let Some(what) = encoder.unruly(time) {
            took += 1;
            if take_over((&d, &c), &mut conv, &mut encoder, &bell, what).unwrap() {
                packets.clear();
            }
            key = true;
        }
        let px: Vec<u32> = (0..320 * 180)
            .map(|i: u32| (i + n as u32 * 7).wrapping_mul(0x40_3020))
            .collect();
        // SAFETY: the pixels are exactly the texture's.
        unsafe { c.UpdateSubresource(&picture, 0, None, px.as_ptr().cast(), 320 * 4, 0) };
        let t = conv.convert(&picture, all, all, &Light::PLAIN).unwrap();
        encoder.input(&t, (time, 333_333), key).unwrap();
    }
    encoder.drain().unwrap();
    encoder.hand(&mut |p| packets.push(p)).unwrap();
    misbehave(None);
    (packets, took, encoder)
}

#[test]
fn an_encoder_that_mixes_the_order_is_replaced() {
    let (packets, took, encoder) = with_an_unruly_one(Unruly::Order, 30, 90);
    assert_eq!(took, 1);
    // The first few are lost with it, and none after them.
    assert!(packets.len() > 75, "{}", packets.len());
    assert!(packets[0].key);
    assert!(packets.windows(2).all(|p| p[1].time > p[0].time));
    // It is a whole video, and plays.
    let path = std::env::temp_dir().join(format!("vanta-order-{}.mp4", std::process::id()));
    let video = crate::mp4::VideoParams {
        width: 320,
        height: 180,
        codec: encoder.codec,
        colour: Colour::Sdr,
    };
    crate::film::make(&path, (crate::film::Form::Mp4, &video, &[]), 0, |out| {
        packets
            .iter()
            .try_for_each(|p| out.video(p.time, p.key, &p.data))
    })
    .unwrap();
    let proof = super::super::prove(&path, Some(3));
    let _ = std::fs::remove_file(&path);
    assert_eq!(proof.faults(), [], "{:?}", proof.lines());
}

/// Five minutes of a picture that hardly changes were ten, when the card's
/// encoder counts pictures and not time.
#[test]
fn an_encoder_that_makes_no_key_frames_is_replaced() {
    let (packets, took, _) = with_an_unruly_one(Unruly::Deaf, 1, 40);
    assert!((6..=8).contains(&took), "{took}");
    assert!(packets.len() >= 38, "{}", packets.len());
    let keys = packets.iter().filter(|p| p.key).map(|p| p.time);
    let end = packets[packets.len() - 1].time;
    let keys: Vec<i64> = keys.chain([end]).collect();
    let most = keys.windows(2).map(|k| k[1] - k[0]).max().unwrap();
    assert!(packets[0].key && most <= 60_000_000, "{keys:?}");
}

/// A screen in HDR hands over its light. This one is not in HDR, and hands
/// it over all the same when asked: white is 1.0.
#[test]
fn a_window_handed_over_as_light_is_the_same_picture() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(false, ORANGE);
    let bell = Arc::new(Bell::new().unwrap());
    let mut c = camera(&w.source(true));
    let target = Target::Window {
        handle: w.handle,
        inside: true,
    };
    let wish = Wish {
        cursor: false,
        least: least_between(60),
        light: true,
    };
    c.eye = Eye::Compositor(Compositor::open(&c.device, target, wish, &bell).unwrap());
    assert!(until(&mut c, |c| c.picture().is_some()));
    let mut conv = Converter::new(&c.device, &c.ctx, (400, 300), 60, false).unwrap();
    let (texture, area) = c.picture().unwrap();
    let (plain, area) = conv.plain(texture, area, &Light::PLAIN).unwrap();
    assert_ne!(plain.as_raw(), texture.as_raw(), "it was light");
    let (w, h, px) = crate::win::read_back(&c.device, &c.ctx, &plain, area).unwrap();
    let i = ((h / 2 * w + w / 2) * 4) as usize;
    for (got, right) in px[i..i + 3].iter().zip([0x20u8, 0x90, 0xF0]) {
        assert!(got.abs_diff(right) <= 1, "{:?}", &px[i..i + 3]);
    }
}

/// The pointer at a place of the screen; back where it was in the end.
struct Pointer(POINT);

impl Pointer {
    fn at(x: i32, y: i32) -> Self {
        let mut was = POINT::default();
        // SAFETY: a valid place for the answer; no memory is passed.
        unsafe {
            GetCursorPos(&mut was).unwrap();
            SetCursorPos(x, y).unwrap();
        }
        Self(was)
    }

    /// Windows draws it now (not after a touch, nor without a mouse).
    fn shows() -> bool {
        let mut info = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a valid place of the size given.
        unsafe { GetCursorInfo(&mut info) }.is_ok() && info.flags == CURSOR_SHOWING
    }
}

impl Drop for Pointer {
    fn drop(&mut self) {
        // SAFETY: no memory is passed.
        let _ = unsafe { SetCursorPos(self.0.x, self.0.y) };
    }
}

/// "Mouse pointer": in the video and in a screenshot when it is on, and in
/// neither when it is off, of a window and of a part of the screen.
#[test]
fn the_pointer_is_in_the_picture_only_when_asked() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(false, ORANGE);
    let part = w.part(0, 0, 400, 300);
    let (left, top) = w.clear();
    let _back = Pointer::at(left + 200, top + 150);
    std::thread::sleep(Duration::from_millis(300));
    if !Pointer::shows() {
        eprintln!("no pointer on this screen: nothing to test");
        return;
    }
    // Something else than the window's colour where the pointer is.
    let there = |w: u32, px: &[u8]| {
        let at = |x: u32, y: u32| ((y * w + x) * 4) as usize;
        (150..182).any(|y| (190..232).any(|x| px[at(x, y)..at(x, y) + 3] != [0x20, 0x90, 0xF0]))
    };
    for source in [w.source(true), part] {
        for cursor in [true, false] {
            let bell = Arc::new(Bell::new().unwrap());
            let mut c = Camera::open(&source, cursor, 60, &bell).unwrap();
            let seen = until(&mut c, |c| {
                let Some((texture, area)) = c.picture() else {
                    return false;
                };
                let (w, h, px) = crate::win::read_back(&c.device, &c.ctx, texture, area).unwrap();
                w >= 232 && h >= 182 && there(w, &px) == cursor
            });
            assert!(seen, "a video of {source:?} with the pointer {cursor}");
            drop(c);
            let shot = one(&source, cursor, false).unwrap();
            let is = there(shot.width, &shot.bgra);
            assert_eq!(is, cursor, "a screenshot of {source:?}");
        }
    }
}

/// A screenshot needs no recorder: of a window without what is around it,
/// and of a small part of the screen.
#[test]
fn one_picture_is_of_what_was_asked_for() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    let w = Shown::new(false, ORANGE);
    let mut c = camera(&w.source(false));
    assert!(until(&mut c, |c| pixel(c, 100, 100) == Some(ORANGE)));
    let whole = size(&c);
    drop(c);
    for (source, size) in [(w.source(false), whole), (w.part(20, 10, 41, 23), (41, 23))] {
        let shot = one(&source, false, true).unwrap();
        assert_eq!((shot.width, shot.height), size, "{source:?}");
        assert_eq!(shot.bgra.len(), (size.0 * size.1 * 4) as usize);
        let middle = ((size.1 / 2 * size.0 + size.0 / 2) * 4) as usize;
        assert_eq!(shot.bgra[middle..middle + 4], [0x20, 0x90, 0xF0, 255]);
        // Only a screen in HDR has a light of its own.
        let hdr = screens::named("").unwrap().hdr().is_some();
        assert_eq!(shot.light.is_some(), hdr);
    }
    let gone = Source::Window {
        handle: 0x7FFF_FFF0,
        inside: false,
    };
    assert!(one(&gone, false, false).is_err());
}

#[test]
fn without_an_encoder_on_the_card_the_processor_does_less_and_does_it() {
    let Some(_one) = ready_for_windows() else {
        return;
    };
    // SAFETY: once a run is enough, and more does no harm.
    unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap() };
    let w = Shown::new(false, ORANGE);
    let opts = VideoOptions {
        source: w.source(true),
        video: Video {
            codec: Codec::Hevc,
            hdr: true,
            ..whole(60)
        },
        cursor: false,
        enter: Vec::new(),
    };
    let bell = Arc::new(Bell::new().unwrap());
    let (mut c, mut conv, mut encoder, fps) = set_up(&opts, &bell, false).unwrap();
    assert!(encoder.is_software());
    assert_eq!((encoder.codec, fps, c.fps), (Codec::H264, 30, 30));
    assert_eq!(encoder.colour(crate::mp4::Light::NONE), Colour::Sdr);
    let (vw, vh) = conv.size();
    assert!(vh <= 1080 && vh > 0);
    assert!(until(&mut c, |c| pixel(c, 50, 50) == Some(ORANGE)));
    let mut packets = Vec::new();
    for n in 0..20 {
        let light = c.light();
        let (picture, area) = c.picture().unwrap();
        let to = fit(area.w, area.h, vw, vh);
        let texture = conv.convert(picture, area, to, &light).unwrap();
        assert!(encoder.wants().unwrap());
        encoder
            .input(&texture, (n * 333_333, 333_333), n == 0)
            .unwrap();
        encoder.hand(&mut |p| packets.push(p)).unwrap();
    }
    assert_eq!(packets.len(), 20, "each is answered at once");
    let made = Made {
        size: (vw, vh),
        fps,
        about: encoder.about,
        codec: encoder.codec,
        colour: Colour::Sdr,
        software: true,
    };
    let px = first_picture(&packets, &made);
    let i = ((vh / 2 * vw + vw / 2) * 4) as usize;
    for (got, right) in px[i..i + 3].iter().zip([0x20u8, 0x90, 0xF0]) {
        assert!(got.abs_diff(right) <= 6, "{:?}", &px[i..i + 3]);
    }
}

/// By hand: it needs a hardware encoder (05 C1's path, whole).
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_a_game_in_a_window_becomes_a_video_at_a_constant_rate() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(true, ORANGE);
    a_game(&w, whole(60), screens::named("").unwrap().size());
    // Smaller, and in another codec where there is one.
    let small = Video {
        codec: Codec::Hevc,
        max_height: 720,
        ..whole(60)
    };
    a_game(&w, small, (1280, 720));
}

fn a_game(w: &Shown, video: Video, size: (u32, u32)) {
    let time = Duration::from_secs(5);
    let (packets, made, _) = recorded(w.source(true), video, time, |_| play(w, 90.0, time));
    assert_eq!((made.size, made.fps, made.software), (size, 60, false));
    // One each sixtieth of a second, from the first on.
    let first = packets[0].time;
    let places: Vec<i64> = packets
        .iter()
        .map(|p| ((p.time - first) * 60 + 5_000_000) / 10_000_000)
        .collect();
    for (p, place) in packets.iter().zip(&places) {
        assert!((p.time - first - place * 10_000_000 / 60).abs() <= 1);
    }
    let missed: i64 = places.windows(2).map(|w| w[1] - w[0] - 1).sum();
    let bytes: usize = packets.iter().map(|p| p.data.len()).sum();
    eprintln!(
        "{:?}: {} frames, {missed} places without one, {bytes} bytes",
        made.codec,
        places.len()
    );
    assert!(places.windows(2).all(|w| w[1] > w[0]));
    assert!(
        places.len() > 285 && missed <= 3,
        "{} {missed}",
        places.len()
    );

    let px = first_picture(&packets, &made);
    let at = |x: u32, y: u32| {
        let i = (y * size.0 + x) as usize * 4;
        [px[i + 2], px[i + 1], px[i]]
    };
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) <= 6);
    // The window's 382 by 253 is narrower than the screen: black at the
    // sides, its own colour in the middle and up to the top.
    let (mw, mh) = (size.0 / 2, size.1 / 2);
    let orange = [0xF0, 0x90, 0x20];
    for (x, y) in [(mw, mh), (mw, 4), (mw, size.1 - 5)] {
        assert!(near(at(x, y), orange), "{x}, {y}: {:?}", at(x, y));
    }
    for (x, y) in [(3, mh), (size.0 - 4, mh)] {
        assert!(near(at(x, y), [0, 0, 0]), "{x}, {y}: {:?}", at(x, y));
    }
}

/// The processor time this process has used, 100 ns.
fn cpu() -> u64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut t = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    // SAFETY: this process, valid out pointers.
    unsafe { GetProcessTimes(GetCurrentProcess(), a, b, c, d).unwrap() };
    [t[2], t[3]]
        .iter()
        .map(|t| (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime))
        .sum::<u64>()
}

/// By hand: a program that draws the same again and again, on a part of the
/// screen, gives no frames; one that changes a shade gives them all.
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_the_same_drawn_again_is_not_encoded_again() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(false, ORANGE);
    let part = w.part(20, 20, 300, 200);
    let time = Duration::from_secs(5);
    for (same, change) in [(true, 0), (false, 1)] {
        let mut spent = 0;
        let (packets, ..) = recorded(part.clone(), whole(60), time, |_| {
            let before = cpu();
            let start = Instant::now();
            let mut n = 0u32;
            while start.elapsed() < time {
                n += 1;
                w.paint(ORANGE ^ (n & change));
                std::thread::sleep(Duration::from_millis(16));
            }
            spent = cpu() - before;
        });
        eprintln!(
            "the same: {same}: {} frames, {:.2} % of a core",
            packets.len(),
            spent as f64 / 5e5
        );
        assert_eq!(packets.len() < 12, same, "{}", packets.len());
    }
}

/// By hand: what a still window costs, and that a recording asked for then
/// begins at once.
#[test]
#[ignore = "needs a hardware video encoder"]
fn native_nothing_moving_costs_a_frame_a_second() {
    let Some(_one) = ready() else { return };
    let w = Shown::new(false, ORANGE);
    let mut spent = 0;
    let mut asked = Instant::now();
    let time = Duration::from_secs(11);
    let (packets, _, came) = recorded(w.source(true), whole(60), time, |r| {
        std::thread::sleep(Duration::from_millis(500));
        let before = cpu();
        std::thread::sleep(Duration::from_secs(10));
        spent = cpu() - before;
        asked = Instant::now();
        r.send(VideoRequest::KeyFrame);
    });
    let late = came
        .iter()
        .zip(&packets)
        .find(|(t, p)| **t > asked && p.key)
        .map(|(t, _)| *t - asked);
    eprintln!(
        "{} frames in 11 s, {:.2} % of a core, a key frame after {late:?}",
        packets.len(),
        spent as f64 / 1e6
    );
    assert!((9..=20).contains(&packets.len()), "{}", packets.len());
}
