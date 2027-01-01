//! What becomes of a recording that nobody could end (`05` C4). Run by
//! hand: they need an encoder and open a small window. What they record is
//! that window alone, and it is deleted.

#![cfg(windows)]
#![allow(unsafe_code)]

/// Ends the tests when the desktop hangs.
#[macro_use]
#[path = "../../../crates/vanta-ui/tests/common/desktop_guard.rs"]
mod desktop_guard;
guard_from_the_start!(desktop_guard::start);
#[path = "support/recorder.rs"]
mod recorder;
#[path = "../../../crates/vanta-capture/tests/support/heard.rs"]
#[allow(dead_code)]
mod support;

use recorder::Recorder;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use vanta_capture::codec::Codec;
use vanta_capture::film::Form;
use vanta_capture::movie::Movie;
use vanta_capture::protocol::{Command, Event, Trim};
use vanta_capture::shot::Kind;
use vanta_capture::source::Source;
use windows::core::{w, BOOL, HSTRING};
use windows::Win32::Foundation::{COLORREF, HMODULE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::*;

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the ordinary answers of a window, with the messages' own
    // arguments.
    unsafe {
        match m {
            // Another colour thirty times a second.
            WM_TIMER => {
                let n = GetWindowLongPtrW(h, GWLP_USERDATA);
                SetWindowLongPtrW(h, GWLP_USERDATA, n + 1);
                let dc = GetDC(Some(h));
                let shade = (n % 200 + 40) as u32;
                let brush = CreateSolidBrush(COLORREF(shade | shade << 8 | 0x40_0000));
                let mut all = RECT::default();
                let _ = GetClientRect(h, &mut all);
                FillRect(dc, &all, brush);
                let _ = DeleteObject(brush.into());
                ReleaseDC(Some(h), dc);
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

/// A small window that is never the same for long.
struct Moving(isize, Option<std::thread::JoinHandle<()>>);

impl Moving {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: a class and a window of this thread; its messages are
            // served here until it is closed.
            unsafe {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    lpszClassName: w!("vanta-files-test"),
                    ..Default::default()
                };
                RegisterClassW(&class);
                let kind = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
                let (class, name) = (w!("vanta-files-test"), w!("VANTA test"));
                let hwnd = CreateWindowExW(
                    kind, class, name, WS_POPUP, 60, 60, 320, 180, None, None, None, None,
                )
                .unwrap();
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                SetTimer(Some(hwnd), 1, 33, None);
                tx.send(hwnd.0 as isize).unwrap();
                let mut m = MSG::default();
                while GetMessageW(&mut m, None, 0, 0).as_bool() {
                    DispatchMessageW(&m);
                }
            }
        });
        Self(rx.recv().unwrap(), Some(thread))
    }

    /// How often it was drawn so far. Windows' timers are as fine as they
    /// are at the time: thirty times a second, or twenty.
    fn drawn(&self) -> usize {
        // SAFETY: a number of the test's own window.
        unsafe { GetWindowLongPtrW(HWND(self.0 as *mut _), GWLP_USERDATA) as usize }
    }

    fn source(&self) -> Source {
        Source::Window {
            handle: self.0,
            inside: false,
        }
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        let hwnd = HWND(self.0 as *mut _);
        // SAFETY: the test's own window.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let _ = self.1.take().map(std::thread::JoinHandle::join);
    }
}

fn start() {
    // SAFETY: this thread's own, and Media Foundation's start.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
    }
}

/// What Windows' reader makes of a file: how long it says it is (seconds;
/// nothing where it does not know), and the times of the pictures it shows
/// from `at` on.
fn shown(path: &Path, at: f64) -> (Option<f64>, Vec<f64>) {
    let mut times = Vec::new();
    // SAFETY: Media Foundation objects made and used here.
    unsafe {
        let url = HSTRING::from(path.as_os_str());
        let reader = MFCreateSourceReaderFromURL(&url, None).unwrap();
        let first = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let whole = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
        let long = reader.GetPresentationAttribute(whole, &MF_PD_DURATION);
        let long = long.ok().and_then(|l| {
            i64::try_from(&l)
                .ok()
                .or(u64::try_from(&l).ok().map(|l| l as i64))
        });
        let all = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
        reader.SetStreamSelection(all, false).unwrap();
        reader.SetStreamSelection(first, true).unwrap();
        let kind = MFCreateMediaType().unwrap();
        kind.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).unwrap();
        kind.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12).unwrap();
        reader.SetCurrentMediaType(first, None, &kind).unwrap();
        if at > 0.0 {
            let to = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(
                (at * 1e7) as i64,
            );
            reader
                .SetCurrentPosition(&windows::core::GUID::zeroed(), &to)
                .unwrap();
        }
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            let (f, t, s) = (
                Some(&raw mut flags),
                Some(&raw mut time),
                Some(&raw mut sample),
            );
            reader.ReadSample(first, 0, None, f, t, s).unwrap();
            if sample.take().is_some() {
                times.push(time as f64 / 1e7);
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
        (long.map(|l| l as f64 / 1e7), times)
    }
}

/// Started for one screenshot it takes it, says where it is and ends.
#[test]
#[ignore = "opens a small window"]
fn native_a_screenshot_needs_no_recording() {
    start();
    let window = Moving::new();
    let folder = std::env::temp_dir().join(format!("vanta-shot-test-{}", std::process::id()));
    for kind in Kind::ALL {
        let began = Instant::now();
        let said = recorder::one_shot(&folder, |o| {
            o.source = window.source();
            o.shots.kind = kind;
        });
        let took = began.elapsed();
        let [Event::Screenshot(path)] = &said[..] else {
            panic!("{said:?}");
        };
        assert_eq!(path.extension().unwrap(), kind.word());
        let bytes = std::fs::metadata(path).unwrap().len();
        eprintln!("{kind:?}: {} ms, {bytes} bytes", took.as_millis());
        assert!(bytes > 100);
        assert!(took < Duration::from_secs(3), "{took:?}");
    }
    let said = recorder::one_shot(&folder, |o| {
        o.source = Source::Window {
            handle: 0x7FFF_FFF0,
            inside: false,
        };
    });
    assert!(
        matches!(&said[..], [Event::Error(e)] if e.starts_with("screenshot: ")),
        "{said:?}"
    );
    std::fs::remove_dir_all(&folder).unwrap();
}

/// A window over the whole screen that has it for itself, as a game's may;
/// for a few seconds, another colour with every picture.
fn full_screen(long: Duration) {
    // SAFETY: a window, a device and a swap chain of this thread, which
    // gives the screen back before it closes them.
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: w!("vanta-full-test"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let (w, h) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let (class, name) = (w!("vanta-full-test"), w!("VANTA test"));
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            class,
            name,
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            w,
            h,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let desc = DXGI_SWAP_CHAIN_DESC {
            BufferDesc: DXGI_MODE_DESC {
                Width: w as u32,
                Height: h as u32,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                ..Default::default()
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            OutputWindow: hwnd,
            Windowed: true.into(),
            SwapEffect: DXGI_SWAP_EFFECT_DISCARD,
            Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH.0 as u32,
        };
        let (mut chain, mut device, mut ctx) = (None, None, None);
        D3D11CreateDeviceAndSwapChain(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_FLAG(0),
            None,
            D3D11_SDK_VERSION,
            Some(&desc),
            Some(&mut chain),
            Some(&mut device),
            None,
            Some(&mut ctx),
        )
        .unwrap();
        let (chain, device, ctx) = (chain.unwrap(), device.unwrap(), ctx.unwrap());
        let whole = chain.SetFullscreenState(true, None);
        let _ = chain.ResizeBuffers(
            0,
            0,
            0,
            DXGI_FORMAT_UNKNOWN,
            DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH,
        );
        let begun = Instant::now();
        let mut n = 0u32;
        while begun.elapsed() < long {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
            let back: ID3D11Texture2D = chain.GetBuffer(0).unwrap();
            let mut view = None;
            device
                .CreateRenderTargetView(&back, None, Some(&mut view))
                .unwrap();
            let shade = (n % 120) as f32 / 120.0;
            ctx.ClearRenderTargetView(
                &view.unwrap(),
                &[0.3 + shade / 2.0, 0.4, 0.8 - shade / 2.0, 1.0],
            );
            let _ = chain.Present(1, DXGI_PRESENT(0));
            n += 1;
        }
        let mut is = BOOL::default();
        let _ = chain.GetFullscreenState(Some(&mut is), None);
        let _ = chain.SetFullscreenState(false, None);
        eprintln!(
            "the screen for itself: {whole:?}, at the end {}, {n} pictures",
            is.as_bool()
        );
        let _ = DestroyWindow(hwnd);
    }
}

/// Every file is looked at once it is saved (`win::prove`): those of each
/// codec, of a picture that moves and one that stands still, and over a
/// game that has the screen for itself are right.
#[test]
#[ignore = "opens windows, one over the whole screen for some seconds; needs an encoder"]
fn native_what_is_saved_is_right() {
    start();
    let window = Moving::new();
    let check = |mut r: Recorder, what: &str| {
        r.say(&Command::Save(None));
        let path = r.wait(|e| match e {
            Event::Saved(p) => Some(p.clone()),
            _ => None,
        });
        let proof = vanta_capture::win::prove(&path, Some(15));
        eprintln!("{what}: {}", proof.lines().join("; "));
        assert_eq!(proof.faults(), [], "{what}");
        // And the recorder thinks the same.
        std::thread::sleep(Duration::from_secs(3));
        assert!(!r.said(|e| matches!(e, Event::Wrong(..))), "{what}");
    };
    for codec in Codec::ALL {
        let r = Recorder::new(|o| {
            o.source = window.source();
            o.video.codec = codec;
        });
        std::thread::sleep(Duration::from_secs(18));
        let made = r.runs;
        check(r, &format!("{codec:?} asked for, {made:?}"));
    }
    let r = Recorder::new(|o| o.source = Source::Screen(String::new()));
    std::thread::sleep(Duration::from_secs(2));
    full_screen(Duration::from_secs(8));
    std::thread::sleep(Duration::from_secs(1));
    check(r, "over the whole screen");
}

/// The recorder is ended in the middle of a recording, as a crash or no
/// power ends it: the file plays up to the last two seconds or so. The next
/// one that starts makes it whole.
#[test]
#[ignore = "opens a small window; needs an encoder"]
fn native_a_recording_outlives_its_recorder() {
    start();
    let window = Moving::new();
    for form in [Form::Mp4, Form::Mkv] {
        let mut r = Recorder::new(|o| {
            o.source = window.source();
            o.form = form;
            o.open = Some(o.folder.join("being recorded.txt"));
        });
        r.say(&Command::Record);
        let path = r.wait(|e| match e {
            Event::RecordingStarted(p) => Some(p.clone()),
            _ => None,
        });
        let (drawn, begun) = (window.drawn(), Instant::now());
        std::thread::sleep(Duration::from_secs(9));
        let rate = (window.drawn() - drawn) as f64 / begun.elapsed().as_secs_f64();
        r.child.kill().unwrap();
        r.child.wait().unwrap();

        let (long, times) = shown(&path, 0.0);
        let last = times.last().copied().unwrap_or_default();
        eprintln!(
            "{form:?}, cut off: says {long:?} s, {} pictures up to {last:.2} s, drawn {rate:.1} times a second",
            times.len()
        );
        assert!(times.len() as f64 > last * rate * 0.9, "none was missed");
        assert!(last > 6.0, "{last}");
        let even = |t: &[f64]| t.windows(2).all(|w| w[1] - w[0] < 1.1);
        assert!(even(&times));

        // The next recorder, in the same folder.
        let (folder, list) = (r.folder.clone(), r.folder.join("being recorded.txt"));
        assert!(list.exists());
        let next = Recorder::new(|o| {
            o.source = window.source();
            o.folder.clone_from(&folder);
            o.open = Some(list.clone());
        });
        let mended = next.wait(|e| match e {
            Event::Mended(p) => Some(p.clone()),
            _ => None,
        });
        assert_eq!(mended, path);
        assert!(!list.exists());
        let (long, times) = shown(&path, 0.0);
        eprintln!(
            "{form:?}, mended: says {long:?} s, {} pictures",
            times.len()
        );
        assert!((times.last().unwrap() - last).abs() < 0.01 && even(&times));
        if form == Form::Mp4 {
            assert!((long.unwrap() - last).abs() < 0.1);
            let (_, late) = shown(&path, last - 2.0);
            eprintln!(
                "from {:.2} on: {} pictures from {:.2}",
                last - 2.0,
                late.len(),
                late[0]
            );
            assert!(late[0] > last - 5.0 && late[0] <= last - 1.9);
        }
        drop(next);
    }
}

/// What the recorder says of a cut.
fn cut(ask: &Trim) -> Vec<Event> {
    let mut recorder = std::process::Command::new(recorder::program());
    let out = recorder.args(ask.args()).output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    said.lines().filter_map(Event::parse).collect()
}

/// A recording is paused for three seconds and marked once, and after its
/// minute it goes on in another file. A part of it is cut out both ways.
#[test]
#[ignore = "opens a small window for two minutes and a half; needs an encoder"]
fn native_a_recording_is_paused_marked_split_and_cut() {
    const S: i64 = 10_000_000;
    start();
    let window = Moving::new();
    for form in [Form::Mp4, Form::Mkv] {
        let mut r = Recorder::new(|o| {
            o.source = window.source();
            o.form = form;
            o.split = 1;
        });
        let secs = |s: u64| std::thread::sleep(Duration::from_secs(s));
        r.say(&Command::Record);
        let first = r.wait(|e| match e {
            Event::RecordingStarted(p) => Some(p.clone()),
            _ => None,
        });
        secs(5);
        r.say(&Command::Hold(true));
        r.wait(|e| matches!(e, Event::Held(true)).then_some(()));
        secs(3);
        r.say(&Command::Hold(false));
        r.wait(|e| matches!(e, Event::Held(false)).then_some(()));
        r.say(&Command::Mark);
        r.wait(|e| matches!(e, Event::Marked(1)).then_some(()));
        // A minute without the pause, and the key frame after it.
        let (drawn, begun) = (window.drawn(), Instant::now());
        secs(54);
        let rate = (window.drawn() - drawn) as f64 / begun.elapsed().as_secs_f64();
        let part = r.wait(|e| match e {
            Event::RecordingPart(p) => Some(p.clone()),
            _ => None,
        });
        assert_eq!(part, first);
        secs(4);
        r.say(&Command::Record);
        let last = r.wait(|e| match e {
            Event::RecordingSaved(p) => Some(p.clone()),
            _ => None,
        });
        assert_ne!(last, first);

        let even = |t: &[f64]| t.windows(2).all(|w| w[1] - w[0] < 1.1);
        for (path, least, most) in [(&first, 59.9, 63.0), (&last, 3.5, 9.0)] {
            let (long, times) = shown(path, 0.0);
            let end = *times.last().unwrap();
            eprintln!(
                "{form:?}: says {long:?} s, {} pictures from {:.3} to {end:.3} s",
                times.len(),
                times[0]
            );
            assert!(times[0] < 0.02 && even(&times));
            assert!((least..most).contains(&end), "{end}");
            // As many as were drawn: none was missed.
            assert!(times.len() as f64 > end * rate * 0.9, "{rate}");
        }
        let movie = Movie::open(std::fs::File::open(&first).unwrap()).unwrap();
        let marks = movie.marks().to_vec();
        eprintln!("marks at {marks:?}, sound: {}", movie.audio().len());
        assert_eq!((marks.len(), marks[0]), (2, 0));
        assert!((4 * S..7 * S).contains(&marks[1]), "{marks:?}");

        // From a moment that is no key frame, over the mark.
        let (from, until) = (movie.picture_at(marks[1] - 3 * S / 2), marks[1] + 6 * S);
        let key = movie.key_before(from);
        assert!(key < from, "{key} {from}");
        for exact in [true, false] {
            let ask = Trim {
                file: first.clone(),
                to: r.folder.join(format!("part {exact}.{}", form.word())),
                from,
                until,
                exact,
            };
            let began = Instant::now();
            let said = cut(&ask);
            let took = began.elapsed().as_millis();
            assert_eq!(said, [Event::Trimmed(exact, ask.to.clone())]);
            let (long, times) = shown(&ask.to, 0.0);
            let end = *times.last().unwrap();
            let right = (until - if exact { from } else { key }) as f64 / S as f64;
            eprintln!(
                "{form:?} cut in {took} ms, {exact}: says {long:?} s of {right:.3}, {} pictures to {end:.3} s",
                times.len()
            );
            assert!(times[0] < 0.02 && even(&times));
            assert!((end - right).abs() < 0.1);
            let part = Movie::open(std::fs::File::open(&ask.to).unwrap()).unwrap();
            assert_eq!(part.audio().len(), movie.audio().len());
            let begins = if exact { from } else { key };
            let near = |m: &&i64| (**m - (marks[1] - begins)).abs() < S / 10;
            assert!(part.marks().iter().any(|m| near(&m)), "{:?}", part.marks());
        }
    }
}
