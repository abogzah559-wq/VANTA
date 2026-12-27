//! The recorder itself, from the screen and the sound card to the file
//! (`05` C3). Run by hand: they need an encoder and a sound card, open a
//! small window and play beeps that are all but silent. What they record is
//! read for those and deleted.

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
mod support;

use recorder::Recorder;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use support::{begins, flashes, heard, mark, marks, pieces, together, MARK, RATE};
use vanta_capture::film::Form;
use vanta_capture::listen::Listen;
use vanta_capture::protocol::{self, Event};
use vanta_capture::sound::Voice;
use vanta_capture::source::Source;
use vanta_capture::win::qpc_100ns;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, FILETIME, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::{MFStartup, MFSTARTUP_FULL, MF_VERSION};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Threading::GetProcessTimes;
use windows::Win32::UI::WindowsAndMessaging::*;

/// How loud the beeps are: hardly to be heard beside the PC.
const SOFT: f32 = 0.01;

static LIGHT: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the ordinary answers of a window, with the messages' own
    // arguments.
    unsafe {
        match m {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(h, &mut ps);
                let colour = if LIGHT.load(Ordering::Relaxed) {
                    0x00FF_FFFF
                } else {
                    0x0020_2020
                };
                let brush = CreateSolidBrush(COLORREF(colour));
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

/// A small window that turns light when a beep is heard.
struct Shown {
    handle: isize,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Shown {
    fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            // SAFETY: a class and a window of this thread; its messages are
            // served here until it is closed.
            unsafe {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    lpszClassName: w!("vanta-sound-test"),
                    ..Default::default()
                };
                RegisterClassW(&class);
                let kind = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
                let (class, name) = (w!("vanta-sound-test"), w!("VANTA test"));
                let hwnd = CreateWindowExW(
                    kind, class, name, WS_POPUP, 60, 60, 320, 180, None, None, None, None,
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
}

impl Drop for Shown {
    fn drop(&mut self) {
        let hwnd = HWND(self.handle as *mut _);
        // SAFETY: the test's own window.
        let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        let _ = self.thread.take().map(std::thread::JoinHandle::join);
    }
}

/// For each beep: when Windows took it from its player and when the light it
/// came with was on the screen (the performance counter's 100 ns).
type Beeps = Arc<Mutex<Vec<(i64, i64)>>>;

/// Instead of a beep every so often, one tone without end: a second of 2 kHz
/// again and again.
const TONE: u64 = RATE as u64;

/// Plays until it is dropped, by a test that failed too: the next one is not
/// to hear it.
struct Player(Arc<AtomicBool>, Option<std::thread::JoinHandle<()>>);

impl Drop for Player {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
        let _ = self.1.take().map(std::thread::JoinHandle::join);
    }
}

/// Plays a beep every `every` samples. With a window, it turns light with
/// each.
fn play(every: u64, window: Option<isize>) -> (Beeps, Player) {
    let beeps = Beeps::default();
    let stop = Arc::new(AtomicBool::new(false));
    let (said, ends) = (Arc::clone(&beeps), Arc::clone(&stop));
    let player = std::thread::spawn(move || {
        // SAFETY: WASAPI and the test's own window, on this thread; the
        // buffer is written within the frames asked for.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
            let flags =
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
            // A tone has no light to keep to: half a second ahead, it does
            // not break off when the PC is busy.
            let ahead = if every == TONE { 5_000_000 } else { 1_000_000 };
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, ahead, 0, &FORMAT, None)
                .unwrap();
            let size = client.GetBufferSize().unwrap();
            let render: IAudioRenderClient = client.GetService().unwrap();
            let (mut written, mut next) = (0u64, every);
            let (mut started, mut dark_at) = (false, None);
            while !ends.load(Ordering::Relaxed) {
                let there = client.GetCurrentPadding().unwrap();
                // Handed over up to here.
                let gone = written - u64::from(there);
                if gone >= next {
                    // Within the 10 ms that were handed over just now.
                    let since = (gone - next) as i64 * 10_000_000 / i64::from(RATE);
                    let handed = qpc_100ns() - since;
                    next += every;
                    if let Some(window) = window {
                        turn(window, true);
                        let _ = DwmFlush();
                        dark_at = Some(Instant::now() + Duration::from_millis(100));
                    }
                    said.lock().unwrap().push((handed, qpc_100ns()));
                }
                if dark_at.is_some_and(|t| Instant::now() >= t) {
                    dark_at = None;
                    turn(window.unwrap_or_default(), false);
                }
                let room = size - client.GetCurrentPadding().unwrap();
                if room >= RATE / 100 {
                    let to = render.GetBuffer(room).unwrap().cast::<f32>();
                    for i in 0..room as usize {
                        let at = (written % every) as usize;
                        let on = written >= every && at < MARK;
                        let s = if every == TONE {
                            (at as f32 / 24.0 * std::f32::consts::TAU).sin() * SOFT
                        } else if on {
                            mark(at) * SOFT
                        } else {
                            0.0
                        };
                        *to.add(i * 2) = s;
                        *to.add(i * 2 + 1) = s;
                        written += 1;
                    }
                    render.ReleaseBuffer(room, 0).unwrap();
                }
                if !started {
                    client.Start().unwrap();
                    started = true;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let _ = client.Stop();
        }
    });
    (beeps, Player(stop, Some(player)))
}

/// The microphone until `ends`: each packet's time and sound, mono. `raw`:
/// as it is, where Windows may take what the PC plays out of it.
fn listen(raw: bool, ends: &AtomicBool, mut each: impl FnMut(i64, Vec<f32>)) {
    // SAFETY: WASAPI on this thread; each buffer is read within the frames
    // Windows says it has.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole).unwrap();
        let client: IAudioClient2 = device.Activate(CLSCTX_ALL, None).unwrap();
        if raw {
            let raw = AudioClientProperties {
                cbSize: size_of::<AudioClientProperties>() as u32,
                eCategory: AudioCategory_Other,
                Options: AUDCLNT_STREAMOPTIONS_RAW,
                ..Default::default()
            };
            let _ = client.SetClientProperties(&raw);
        }
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 5_000_000, 0, &FORMAT, None)
            .unwrap();
        let capture: IAudioCaptureClient = client.GetService().unwrap();
        client.Start().unwrap();
        while !ends.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            while capture.GetNextPacketSize().unwrap() > 0 {
                let (mut data, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0u64);
                capture
                    .GetBuffer(&mut data, &mut n, &mut flags, None, Some(&mut at))
                    .unwrap();
                let both = std::slice::from_raw_parts(data.cast::<[f32; 2]>(), n as usize);
                let sound = both.iter().map(|s| (s[0] + s[1]) / 2.0).collect();
                capture.ReleaseBuffer(n).unwrap();
                each(at as i64, sound);
            }
        }
        let _ = client.Stop();
    }
}

/// How long after Windows took a beep from its player it is heard, ms, where
/// the microphone cannot tell: the PC is muted. Measured on the laptop.
const HEARD_AFTER: f64 = 112.0;

/// Whether the PC's sound is off: what the microphone hears are no beeps.
fn muted() -> bool {
    // SAFETY: a plain question to live objects, on a thread with COM.
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
        let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).unwrap();
        volume.GetMute().unwrap().as_bool()
    }
}

/// The microphone, to know how long after Windows took them from their player
/// the beeps are really heard, ms. Only the beeps are looked for in what it
/// hears, and it is not kept.
fn ear() -> impl FnOnce(&Beeps) -> f64 {
    let stop = Arc::new(AtomicBool::new(false));
    let ends = Arc::clone(&stop);
    let listens = std::thread::spawn(move || {
        let (mut sound, mut times) = (Vec::new(), Vec::new());
        listen(true, &ends, |at, piece| {
            times.push((sound.len(), at));
            sound.extend(piece);
        });
        (sound, times)
    });
    move |beeps| {
        stop.store(true, Ordering::Relaxed);
        let (sound, times) = listens.join().unwrap();
        let after = |(taken, _): &(i64, i64)| {
            let (from, at) = times[times.partition_point(|t| t.1 <= *taken).checked_sub(1)?];
            let ahead = (taken - at) * i64::from(RATE) / 10_000_000;
            sound.get(from + ahead as usize..)?.get(..RATE as usize / 4)
        };
        let beeps = beeps.lock().unwrap();
        let pieces: Vec<&[f32]> = beeps.iter().filter_map(after).collect();
        let find = |pieces: &[&[f32]]| {
            let (later, clear) = together(pieces);
            (later as f64 * 1e3 / f64::from(RATE), clear)
        };
        let (later, clear) = find(&pieces);
        // Each half of them for itself: what else is heard in the room is
        // not at the same place in both.
        let halves = pieces.split_at(pieces.len() / 2);
        let halves = [find(halves.0).0, find(halves.1).0];
        let n = pieces.len();
        eprintln!(
            "{n} beeps, heard after {later:.1} ms, {clear:.1} times as clear as the rest, \
             the halves {halves:.1?}"
        );
        if !muted() && clear > 1.5 && halves.iter().all(|h| (h - later).abs() < 3.0) {
            later
        } else {
            HEARD_AFTER
        }
    }
}

/// A moment of the microphone each minute, and when it began. In memory only.
///
/// In a quiet room Windows takes all of it out and puts a noise of its own
/// in, that is the same from the opening of each stream on: what the
/// recorder is given then is this, but later by as much as it was opened
/// later. It is as good to measure with.
fn moments() -> impl FnOnce() -> Vec<(i64, Vec<f32>)> {
    let stop = Arc::new(AtomicBool::new(false));
    let ends = Arc::clone(&stop);
    let listens = std::thread::spawn(move || {
        let mut all: Vec<(i64, Vec<f32>)> = Vec::new();
        let mut next = qpc_100ns() + 200_000_000;
        listen(false, &ends, |at, piece| {
            if at >= next {
                next += 600_000_000;
                all.push((at, Vec::new()));
            }
            if let Some((_, moment)) = all.last_mut().filter(|(_, m)| m.len() < MOMENT) {
                moment.extend(piece);
            }
        });
        all.retain(|(_, m)| m.len() >= MOMENT);
        all
    });
    move || {
        stop.store(true, Ordering::Relaxed);
        listens.join().unwrap()
    }
}

/// How long a moment is, samples.
const MOMENT: usize = RATE as usize / 2;

/// Where in `sound` the moment is, samples, and how alike they are, 0 to 1.
fn find(moment: &[f32], sound: &[f32]) -> (usize, f64) {
    let own = |s: &[f32]| s.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
    // The low hum of a room is the same again and again: less of it.
    let hiss = |s: &[f32]| {
        let was = std::iter::once(0.0).chain(s.iter().copied());
        s.iter()
            .zip(was)
            .map(|(s, was)| s - 0.5 * was)
            .collect::<Vec<f32>>()
    };
    let (moment, sound) = (hiss(&moment[..MOMENT]), hiss(sound));
    let (moment, sound) = (&moment[..], &sound[..]);
    let much = own(moment);
    let like = |at: usize| {
        let there = &sound[at..at + MOMENT];
        let both = there
            .iter()
            .zip(moment)
            .map(|(a, b)| f64::from(a * b))
            .sum::<f64>();
        both / (much * own(there)).sqrt().max(1e-12)
    };
    let places = 0..sound.len().saturating_sub(MOMENT);
    let all = places.map(|at| (at, like(at)));
    all.max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0))
}

/// 48 kHz stereo floats.
const FORMAT: WAVEFORMATEX = WAVEFORMATEX {
    wFormatTag: 3,
    nChannels: 2,
    nSamplesPerSec: RATE,
    nAvgBytesPerSec: RATE * 8,
    nBlockAlign: 8,
    wBitsPerSample: 32,
    cbSize: 0,
};

fn turn(window: isize, light: bool) {
    LIGHT.store(light, Ordering::Relaxed);
    let now = RDW_INVALIDATE | RDW_UPDATENOW;
    // SAFETY: the test's own window.
    let _ = unsafe { RedrawWindow(Some(HWND(window as *mut _)), None, None, now) };
}

fn start() {
    // SAFETY: this thread's own, and Media Foundation's start.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        MFStartup(MF_VERSION, MFSTARTUP_FULL).unwrap();
    }
}

fn average(of: &[f64]) -> f64 {
    of.iter().sum::<f64>() / of.len() as f64
}

/// How much later than its beep each light was on the screen (ms), when a
/// beep is heard so long after Windows took it.
fn made(beeps: &[(i64, i64)], heard_after: f64) -> f64 {
    let one = |(taken, light): &(i64, i64)| (light - taken) as f64 / 1e4;
    average(&beeps.iter().map(one).collect::<Vec<_>>()) - heard_after
}

/// The middle one of `of`, and how far from it the middle half of them is.
fn middle(mut of: Vec<f64>) -> (f64, f64) {
    of.sort_by(f64::total_cmp);
    let n = of.len();
    (of[n / 2], (of[n * 3 / 4] - of[n / 4]) / 2.0)
}

/// For each light in the file, how much later than its beep it is, against
/// how that one was made (ms). Less than zero: the sound is late.
fn apart(path: &std::path::Path, track: usize, beeps: &[(i64, i64)], heard_after: f64) -> Vec<f64> {
    let (sound, windows) = heard(path, track);
    // Of an MKV Windows' own time is the one there is to go by.
    let mkv = path.extension().is_some_and(|e| e == "mkv");
    let from = if mkv { windows } else { begins(path, track) };
    eprintln!("the sound begins at {:.1} ms", from * 1e3);
    assert!((from - windows).abs() < 0.0108, "{from}, {windows}");
    let marks = marks(&sound).into_iter();
    let marks: Vec<f64> = marks.map(|k| from + k as f64 / f64::from(RATE)).collect();
    let near = |light: &f64| {
        let far = |m: &&f64| (**m - light).abs();
        let mark = marks.iter().min_by(|a, b| far(a).total_cmp(&far(b)))?;
        ((mark - light).abs() < 0.2).then_some((light - mark) * 1e3)
    };
    // One that the start cuts in two is not found where it was.
    let whole = flashes(path).into_iter().filter(|l| *l > 0.2);
    let there: Vec<f64> = whole.filter_map(|l| near(&l)).collect();
    // The screen shows a light a picture sooner or later, and the file has
    // it where the screen did: each against its own. Which of them the first
    // one is, is where they are most alike.
    let made: Vec<f64> = beeps
        .iter()
        .map(|b| self::made(&[*b], heard_after))
        .collect();
    let alike = |from: usize| -> Vec<f64> {
        there
            .iter()
            .zip(&made[from..])
            .map(|(t, m)| t - m)
            .collect()
    };
    let spread = |off: &[f64]| {
        let mean = average(off);
        off.iter().map(|o| (o - mean).powi(2)).sum::<f64>()
    };
    let all = (0..=made.len().saturating_sub(there.len())).map(alike);
    all.min_by(|a, b| spread(a).total_cmp(&spread(b)))
        .unwrap_or_default()
}

/// Records this for so long; the file.
fn record(r: &mut Recorder, time: Duration) -> PathBuf {
    r.say(&protocol::Command::Record);
    r.wait(|e| matches!(e, Event::RecordingStarted(_)).then_some(()));
    std::thread::sleep(time);
    r.say(&protocol::Command::Record);
    r.wait(|e| match e {
        Event::RecordingSaved(p) => Some(p.clone()),
        _ => None,
    })
}

/// Whether all of the PC is recorded or only the app in the window, a beep
/// is with the light it came with.
#[test]
#[ignore = "plays all but silent beeps; needs an encoder and a sound card"]
fn native_a_beep_is_with_its_light() {
    start();
    let shown = Shown::new();
    let source = Source::Window {
        handle: shown.handle,
        inside: false,
    };
    let (beeps, playing) = play(u64::from(RATE) / 2, Some(shown.handle));
    for (listen, form) in [
        (Listen::Everything, Form::Mp4),
        (Listen::Game, Form::Mp4),
        (Listen::Everything, Form::Mkv),
    ] {
        let mut r = Recorder::new(|o| {
            o.form = form;
            o.source = source.clone();
            o.listen = Some(listen.clone());
        });
        beeps.lock().unwrap().clear();
        let hears = ear();
        let recording = record(&mut r, Duration::from_secs(8));
        r.say(&protocol::Command::Save(Some(5)));
        let clip = r.wait(|e| match e {
            Event::Saved(p) => Some(p.clone()),
            _ => None,
        });
        let later = hears(&beeps);
        let made = beeps.lock().unwrap().clone();
        for (what, path, least) in [("recording", recording, 13), ("clip", clip, 8)] {
            let off = apart(&path, 0, &made, later);
            // One may be on the picture beside its own.
            let (mostly, n) = (middle(off.clone()).0, off.len());
            let far = off.iter().fold(0.0f64, |m, o| m.max((o - mostly).abs()));
            eprintln!("{form:?}, {listen:?}, {what}: {n} beeps, light {mostly:.1} ms after them, each within {far:.1}");
            assert!(n >= least, "{n}");
            // Drawn is not seen: the screen takes a picture's time to show it
            // and some of its own. The video's pictures are as far apart.
            assert!((-10.0..35.0).contains(&mostly) && far < 18.0, "{off:?}");
        }
    }
    drop(playing);
}

/// Minute by minute, how much later than its beep the light is in a file
/// (ms), of the sound track `track`; and how sure that is.
fn by_minute(path: &std::path::Path, track: usize, lights: &[f64]) -> Vec<(f64, f64)> {
    const LONG: usize = RATE as usize * 3 / 10;
    let lights: Vec<f64> = lights.iter().copied().skip(2).step_by(4).collect();
    // A beep is some 80 ms after its light.
    let from: Vec<f64> = lights.iter().map(|l| l - 0.05).collect();
    let mut minutes: Vec<Vec<f64>> = Vec::new();
    for (light, piece) in lights.iter().zip(pieces(path, track, &from, LONG)) {
        let minute = (light / 60.0) as usize;
        minutes.resize_with(minutes.len().max(minute + 1), Vec::new);
        if let ([mark, ..], LONG) = (&marks(&piece)[..], piece.len()) {
            minutes[minute].push(50.0 - *mark as f64 * 1e3 / f64::from(RATE));
        }
    }
    // Not what is left at the end.
    minutes.retain(|m| m.len() >= 10);
    minutes.into_iter().map(middle).collect()
}

/// Minute by minute, against the first (ms): how much later the
/// microphone's sound is in the file than the pictures of its time, how
/// alike the two sounds are, and how far the file's clock is from the PC's
/// (it is the sound card's). `started`: when the recording was told to begin;
/// it does up to two seconds before, and its microphone was opened some
/// seconds after this one. `shown`: when each light was on the screen.
fn spoken(
    path: &std::path::Path,
    started: i64,
    moments: &[(i64, Vec<f32>)],
    shown: &[i64],
) -> Vec<(f64, f64, f64)> {
    let rate = f64::from(RATE);
    let after = |t: i64, from: i64| (t - from) as f64 / 1e7;
    let Some((first, moment)) = moments.first() else {
        return Vec::new();
    };
    let lights = flashes(path);
    let about = after(*first, started) - 0.1;
    let there = pieces(path, 2, &[about], RATE as usize * 12 + MOMENT);
    let (at, alike) = find(moment, &there[0]);
    let first_at = about + at as f64 / rate;
    let from: Vec<f64> = moments[1..]
        .iter()
        .map(|(t, _)| first_at + after(*t, *first) - 0.05)
        .collect();
    let there = pieces(path, 2, &from, RATE as usize / 10 + MOMENT);
    let others = moments[1..].iter().zip(&there).map(|((_, moment), there)| {
        let (at, alike) = find(moment, there);
        (at as f64 * 1e3 / rate - 50.0, alike)
    });
    let all: Vec<(f64, f64)> = std::iter::once((0.0, alike)).chain(others).collect();
    // How much later than `first_at` says the pictures of a time are, ms: of
    // those within 15 s, as each is up to half a picture off.
    let clock = |t: i64| {
        let near = shown.iter().filter(|s| (**s - t).abs() < 150_000_000);
        let off = near.filter_map(|s| {
            let there = first_at + after(*s, *first);
            let i = lights.partition_point(|l| *l < there - 0.2);
            let off = lights.get(i)? - there;
            (off < 0.2).then_some(off * 1e3)
        });
        middle(off.collect()).0
    };
    let base = clock(*first);
    all.iter()
        .zip(moments)
        .map(|((at, alike), (t, _))| {
            let clock = clock(*t) - base;
            (at - clock, *alike, clock)
        })
        .collect()
}

/// How long a process has kept a processor busy, seconds.
fn busy(child: &Child) -> f64 {
    let h = HANDLE(child.as_raw_handle());
    let mut t = [FILETIME::default(); 4];
    let [a, b, kernel, user] = &mut t;
    // SAFETY: the test's own child; the times are written here.
    unsafe { GetProcessTimes(h, a, b, kernel, user) }.unwrap();
    let long =
        |t: FILETIME| ((u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)) as f64;
    (long(t[2]) + long(t[3])) / 1e7
}

/// The sound stays with the pictures for an hour (`VANTA_TEST_MINUTES`),
/// whatever each device's clock does: all of the PC and the microphone in
/// one recording, one app in another.
#[test]
#[ignore = "takes an hour; needs an encoder and a sound card"]
fn native_the_sound_stays_with_the_pictures() {
    let minutes = std::env::var("VANTA_TEST_MINUTES").ok();
    let minutes: u64 = minutes.and_then(|m| m.parse().ok()).unwrap_or(60);
    start();
    // SAFETY: for as long as this thread lives: the screen stays on.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED) };
    let shown = Shown::new();
    let source = Source::Window {
        handle: shown.handle,
        inside: false,
    };
    let (beeps, playing) = play(u64::from(RATE) / 2, Some(shown.handle));
    let moments = moments();
    let mut all = Recorder::new(|o| {
        o.source = source.clone();
        o.mic = true;
    });
    let mut game = Recorder::new(|o| {
        o.source = source.clone();
        o.listen = Some(Listen::Game);
    });
    std::thread::sleep(Duration::from_secs(1));
    beeps.lock().unwrap().clear();
    let hears = ear();
    let started = qpc_100ns();
    for r in [&mut all, &mut game] {
        r.say(&protocol::Command::Record);
        r.wait(|e| matches!(e, Event::RecordingStarted(_)).then_some(()));
    }
    let from = Instant::now();
    std::thread::sleep(Duration::from_secs(10));
    // Once for all.
    let later = hears(&beeps);
    let (was, long) = ([busy(&all.child), busy(&game.child)], Instant::now());
    std::thread::sleep((from + Duration::from_secs(minutes * 60 + 5)) - Instant::now());
    let is = [busy(&all.child), busy(&game.child)];
    let load = [0, 1].map(|i| (is[i] - was[i]) / long.elapsed().as_secs_f64() * 100.0);
    eprintln!(
        "a processor is busy {:.2} % and {:.2} % of the time",
        load[0], load[1]
    );
    let files = [&mut all, &mut game].map(|r| {
        r.say(&protocol::Command::Record);
        r.wait(|e| match e {
            Event::RecordingSaved(p) => Some(p.clone()),
            _ => None,
        })
    });
    drop(playing);
    let moments = moments();

    let beeps = std::mem::take(&mut *beeps.lock().unwrap());
    let made: Vec<f64> = beeps.chunks(120).map(|m| made(m, later)).collect();
    let mut wrong = Vec::new();
    for (name, file, tracks) in [("all", &files[0], 2), ("one app", &files[1], 1)] {
        let lights = flashes(file);
        for track in 0..tracks {
            let off = by_minute(file, track, &lights);
            assert!(off.len() as u64 >= minutes, "{}", off.len());
            let unsure = off.iter().filter(|(_, about)| *about > 10.0).count();
            let off: Vec<f64> = off.iter().zip(&made).map(|((o, _), m)| o - m).collect();
            let text: Vec<String> = off.iter().map(|o| format!("{o:.1}")).collect();
            eprintln!(
                "{name}, track {track}: {} ({unsure} unsure)",
                text.join(" ")
            );
            // How far it goes from where it mostly is; up to a picture of this
            // is the video's own steps of 16.7 ms. Where it mostly is, is
            // known to some 10 ms: how long the PC takes to play a beep and
            // to show a light.
            let mostly = middle(off.clone()).0;
            let far = off.iter().fold(0.0f64, |m, o| m.max((o - mostly).abs()));
            if far >= 20.0 || !(-10.0..35.0).contains(&mostly) || unsure > 0 {
                wrong.push(format!("{name}, track {track}: {far:.1}"));
            }
        }
    }
    let shown: Vec<i64> = beeps.iter().map(|b| b.1).collect();
    let spoken = spoken(&files[0], started, &moments, &shown);
    let text = |one: &dyn Fn(&(f64, f64, f64)) -> String| {
        let all: Vec<String> = spoken.iter().map(one).collect();
        all.join(" ")
    };
    eprintln!(
        "the microphone: {}",
        text(&|(at, alike, _)| format!("{at:.1} ({alike:.2})"))
    );
    eprintln!("the file's clock: {}", text(&|s| format!("{:.1}", s.2)));
    // Not where the two are nothing alike.
    let alike = spoken.iter().filter(|s| s.1 > 0.6);
    let found: Vec<f64> = alike.map(|s| s.0).collect();
    let far = found.iter().fold(0.0f64, |m, at| m.max(at.abs()));
    if far >= 20.0 || (found.len() as u64) < minutes / 2 {
        wrong.push(format!("the microphone: {far:.1}, {} found", found.len()));
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Beeps for the tests below, in a program of another name.
#[test]
#[ignore = "started by another test"]
fn beeps_until_its_input_ends() {
    let every = std::env::var("VANTA_TEST_BEEPS").ok();
    let Some(every) = every.and_then(|e| e.parse().ok()) else {
        return;
    };
    let (_, playing) = play(every, None);
    let _ = std::io::stdin().read_line(&mut String::new());
    drop(playing);
}

/// How far apart the two programs' beeps are, samples.
const OURS: u64 = RATE as u64 / 2;
const OTHERS: u64 = RATE as u64 * 2 / 5;

/// This test's program under another name, playing until dropped.
struct Other(Child, PathBuf);

/// The one that is heard, and the one to leave out.
const GAME: &str = "vanta-test-game.exe";
const OTHER: &str = "vanta-test-other.exe";

impl Other {
    fn new(name: &str, every: u64) -> Self {
        let path = std::env::temp_dir().join(name);
        // Another of them may run.
        let _ = std::fs::copy(std::env::current_exe().unwrap(), &path);
        let child = Command::new(&path)
            .args(["beeps_until_its_input_ends", "--exact", "--ignored"])
            .env("VANTA_TEST_BEEPS", every.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        Self(child, path)
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
        let _ = std::fs::remove_file(&self.1);
    }
}

/// How far apart the beeps in a file are, samples, and how loud it gets.
fn steps(path: &std::path::Path) -> (Vec<u64>, f32) {
    let (sound, _) = heard(path, 0);
    let loud = sound.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if loud < SOFT / 10.0 {
        return (Vec::new(), loud);
    }
    let all = marks(&sound);
    (all.windows(2).map(|w| (w[1] - w[0]) as u64).collect(), loud)
}

/// The apps that are left out are not in the recording, begun before it or
/// after, and the others are, whole.
#[test]
#[ignore = "plays all but silent beeps; needs an encoder and a sound card"]
fn native_apps_are_left_out() {
    start();
    let shown = Shown::new();
    let own = std::env::current_exe().unwrap();
    let own = own.file_name().unwrap().to_string_lossy().into_owned();
    let but = |names: &[&str]| {
        let source = Source::Window {
            handle: shown.handle,
            inside: false,
        };
        let names = names.iter().map(|n| (*n).to_owned()).collect();
        Recorder::new(|o| {
            o.source = source;
            o.listen = Some(Listen::But(names));
        })
    };
    let only = |steps: &[u64], every: u64| steps.iter().all(|s| s.abs_diff(every) < 240);

    let game = Other::new(GAME, OURS);
    std::thread::sleep(Duration::from_millis(1000));
    // It begins while the recording runs.
    let mut r = but(&[OTHER]);
    r.say(&protocol::Command::Record);
    std::thread::sleep(Duration::from_secs(2));
    let other = Other::new(OTHER, OTHERS);
    std::thread::sleep(Duration::from_secs(4));
    r.say(&protocol::Command::Record);
    let path = r.wait(|e| match e {
        Event::RecordingSaved(p) => Some(p.clone()),
        _ => None,
    });
    let (without, _) = steps(&path);
    eprintln!("the other left out: {without:?}");
    assert!(without.len() >= 8 && only(&without, OURS));
    drop((r, game));

    // The one left out started the other: that one stays.
    let (_, playing) = play(OURS, None);
    let mut r = but(&[&own]);
    let (without, _) = steps(&record(&mut r, Duration::from_secs(4)));
    eprintln!("ours left out: {without:?}");
    assert!(without.len() >= 7 && only(&without, OTHERS));
    drop(r);

    let mut r = but(&[&own, OTHER]);
    let (without, loud) = steps(&record(&mut r, Duration::from_secs(2)));
    eprintln!("both left out: {without:?}, as loud as {loud}");
    assert!(without.is_empty() && loud < SOFT / 10.0);
    drop(r);

    let mut r = but(&[]);
    let (with, _) = steps(&record(&mut r, Duration::from_secs(4)));
    eprintln!("none left out: {with:?}");
    assert!(!only(&with, OURS) && !only(&with, OTHERS));
    drop((r, other));
    drop(playing);
}

/// With every processor busy, as in a game, no piece of one app's sound is
/// lost: Windows keeps it for 40 ms only.
#[test]
#[ignore = "plays an all but silent tone; needs an encoder and a sound card"]
fn native_nothing_is_lost_while_the_pc_is_busy() {
    start();
    let shown = Shown::new();
    let source = Source::Window {
        handle: shown.handle,
        inside: false,
    };
    let (_, playing) = play(TONE, None);
    let mut r = Recorder::new(|o| {
        o.source = source;
        o.listen = Some(Listen::Game);
    });
    let stop = Arc::new(AtomicBool::new(false));
    let all = std::thread::available_parallelism().map_or(4, usize::from);
    let busy: Vec<_> = (0..all)
        .map(|_| {
            let ends = Arc::clone(&stop);
            std::thread::spawn(move || {
                while !ends.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
        })
        .collect();
    std::thread::sleep(Duration::from_millis(2500));
    let path = record(&mut r, Duration::from_secs(10));
    stop.store(true, Ordering::Relaxed);
    busy.into_iter().for_each(|b| b.join().unwrap());
    drop(playing);
    assert_eq!(lost(&path, 9), 0.0);
}

/// How much of a tone without end is missing in a file of at least `least`
/// seconds, ms.
fn lost(path: &std::path::Path, least: usize) -> f64 {
    let sound = heard(path, 0).0;
    // The loudest of every 2.5 ms: the tone is in each.
    let loud = |b: &[f32]| b.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let each: Vec<f32> = sound.chunks(120).map(loud).collect();
    let (_, whole) = each.split_at(80);
    let whole = &whole[..whole.len() - 20];
    let usual = middle(whole.iter().map(|s| f64::from(*s)).collect()).0;
    // Where each hole begins and how long it is, ms.
    let mut holes: Vec<(f64, f64)> = Vec::new();
    for (i, s) in (80..).zip(whole) {
        let at = f64::from(i) * 2.5;
        match holes.last_mut() {
            // Another sound on top of it may make it quieter for a moment.
            _ if f64::from(*s) >= usual / 50.0 => {}
            Some((from, long)) if *from + *long == at => *long += 2.5,
            _ => holes.push((at, 2.5)),
        }
    }
    let long = holes.iter().fold(0.0, |all, h| all + h.1);
    eprintln!(
        "{:.1} s of a tone as loud as {usual:.4}, {long} ms of it lost {holes:?}",
        sound.len() as f64 / 48e3
    );
    assert!(sound.len() > least * RATE as usize && usual > 0.001);
    long
}

/// This process could play, and does not: until it is dropped.
fn could_play() -> IAudioClient {
    // SAFETY: WASAPI on this thread, for this process.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole).unwrap();
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
        let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &FORMAT, None)
            .unwrap();
        client
    }
}

/// The game's sound is whole whatever begins to play and ends, heard or left
/// out, also when what started them all could play too.
#[test]
#[ignore = "plays an all but silent tone; needs an encoder and a sound card"]
fn native_the_game_is_whole_while_others_come_and_go() {
    start();
    let launcher = could_play();
    assert_eq!(lost_while_others_come_and_go(), 0.0);
    drop(launcher);
    // It plays, though nothing loud: hearing it is hearing all it started.
    // Windows itself loses 30 to 50 ms of that each time one of them begins
    // or ends, and nothing is to be done about it.
    let (_, playing) = play(u64::MAX, None);
    let lost = lost_while_others_come_and_go();
    drop(playing);
    assert!(lost < 6.0 * 50.0, "{lost}");
}

fn lost_while_others_come_and_go() -> f64 {
    let shown = Shown::new();
    let game = Other::new(GAME, TONE);
    std::thread::sleep(Duration::from_millis(1000));
    let mut r = Recorder::new(|o| {
        o.source = Source::Window {
            handle: shown.handle,
            inside: false,
        };
        o.listen = Some(Listen::But(vec![OTHER.to_owned()]));
    });
    std::thread::sleep(Duration::from_millis(2500));
    r.say(&protocol::Command::Record);
    r.wait(|e| matches!(e, Event::RecordingStarted(_)).then_some(()));
    for name in [OTHER, "vanta-test-third.exe", OTHER] {
        std::thread::sleep(Duration::from_millis(500));
        let other = Other::new(name, OTHERS);
        std::thread::sleep(Duration::from_millis(1500));
        drop(other);
    }
    r.say(&protocol::Command::Record);
    let path = r.wait(|e| match e {
        Event::RecordingSaved(p) => Some(p.clone()),
        _ => None,
    });
    drop(game);
    lost(&path, 5)
}

/// The microphone and the PC have a track each after the mix, as loud as
/// they are asked to be.
#[test]
#[ignore = "plays all but silent beeps; needs an encoder and a microphone"]
fn native_the_microphone_has_a_track_of_its_own() {
    start();
    for form in [Form::Mp4, Form::Mkv] {
        eprintln!("{form:?}");
        own_tracks(form);
    }
}

fn own_tracks(form: Form) {
    let shown = Shown::new();
    let source = Source::Window {
        handle: shown.handle,
        inside: false,
    };
    let (_, playing) = play(OURS, None);
    let mut r = Recorder::new(|o| {
        o.form = form;
        o.source = source;
        // As it is played: a device may make it louder.
        o.listen = Some(Listen::Game);
        o.mic = true;
    });
    // The loudest of each in a second and a half: three beeps.
    let loudest = |r: &mut Recorder| {
        let (mut most, until) = ([0.0f32; 2], Instant::now() + Duration::from_millis(1500));
        while Instant::now() < until {
            let levels = r.wait(|e| match e {
                Event::Levels(l) => Some(*l),
                _ => None,
            });
            most = [most[0].max(levels[0]), most[1].max(levels[1])];
        }
        most
    };
    r.say(&protocol::Command::Meters(true));
    let whole = loudest(&mut r);
    r.say(&protocol::Command::Gain(Voice::Pc, 0.5));
    let _ = loudest(&mut r);
    let half = loudest(&mut r);
    eprintln!("levels {whole:?}, the PC at half {half:?}");
    assert!(whole[0] > SOFT / 2.0 && whole[1] > 0.0);
    assert!((half[0] / whole[0] - 0.5).abs() < 0.1);
    r.say(&protocol::Command::Meters(false));
    let path = record(&mut r, Duration::from_secs(3));
    let long: Vec<usize> = (0..3).map(|t| heard(&path, t).0.len()).collect();
    eprintln!("samples in each: {long:?}");
    assert!(long.iter().all(|n| n.abs_diff(long[0]) <= 1024));
    let (pc, mic) = (marks(&heard(&path, 1).0), marks(&heard(&path, 2).0));
    // The microphone may hear them; when it does, a moment after.
    for (a, b) in pc.iter().zip(&mic) {
        eprintln!(
            "beep at {a}, in the microphone {:.1} ms later",
            (*b as f64 - *a as f64) / 48.0
        );
    }
    assert!(pc.len() >= 5);

    // Muted, a voice is in neither its own track nor the mix.
    let mut muted = |pc: f32, mic: f32| {
        r.say(&protocol::Command::Gain(Voice::Pc, pc));
        r.say(&protocol::Command::Gain(Voice::Mic, mic));
        // A recording begins up to two seconds back, at a whole picture.
        std::thread::sleep(Duration::from_millis(2500));
        let path = record(&mut r, Duration::from_secs(2));
        [0, 1, 2].map(|t| {
            let sound = heard(&path, t).0;
            sound.iter().fold(0.0f32, |m, s| m.max(s.abs()))
        })
    };
    let only_pc = muted(1.0, 0.0);
    let only_mic = muted(0.0, 1.0);
    let none = muted(0.0, 0.0);
    eprintln!("the PC alone {only_pc:?}, the microphone {only_mic:?}, neither {none:?}");
    assert!(only_pc[2] < 1e-4 && (only_pc[0] / only_pc[1] - 1.0).abs() < 0.05);
    assert!(only_mic[1] < 1e-4 && (only_mic[0] / only_mic[2] - 1.0).abs() < 0.05);
    assert!(none.iter().all(|s| *s < 1e-4));
    drop(playing);
}
