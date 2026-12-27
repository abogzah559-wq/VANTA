//! The app and its recorder together (`05` C5), by hand: the instant replay
//! begins with a chosen app, its keys save and mute, and a toast says what
//! came of it. What is recorded is a small window of the test's own, alone,
//! and it is deleted. Needs `cargo build -p vanta-capture-app` before.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;
#[path = "support/page_lab.rs"]
mod page_lab;

use std::cell::Cell;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use vanta::home::{
    capture_files, capture_gallery as gallery, capture_host, capture_page, pages, toasts,
};
use vanta::recorder::State;
use vanta::{recorder_host, report};
use vanta_core::shortcut::{Action, Shortcut};
use vanta_ui::widgets::Role;
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, FillRect, GetDC, ReleaseDC};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use page_lab::*;

const VK_RETURN: u16 = 0x0D;
const VK_RIGHT: u16 = 0x27;

unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: the ordinary answers of a window, with the messages' own
    // arguments.
    unsafe {
        match m {
            // Another green thirty times a second.
            WM_TIMER => {
                let n = GetWindowLongPtrW(h, GWLP_USERDATA);
                SetWindowLongPtrW(h, GWLP_USERDATA, n + 1);
                let dc = GetDC(Some(h));
                let shade = (n % 60 + 160) as u32;
                let brush = CreateSolidBrush(COLORREF(shade << 8));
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

/// The app that is recorded: this test's program again, with a window in
/// front until it is stopped.
#[test]
#[ignore = "started by the other test"]
fn a_window_in_front() {
    // SAFETY: a class and a window of this thread, whose messages are
    // served here; the key is one no keyboard has, pressed so that Windows
    // lets this program come to the front.
    unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(proc),
            lpszClassName: w!("vanta-host-test"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let (class, name) = (w!("vanta-host-test"), w!("VANTA test"));
        let kind = WS_OVERLAPPEDWINDOW;
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST,
            class,
            name,
            kind,
            60,
            60,
            640,
            400,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0xE8),
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let keys = [key(Default::default()), key(KEYEVENTF_KEYUP)];
        SendInput(&keys, size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(hwnd);
        SetTimer(Some(hwnd), 1, 33, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            DispatchMessageW(&m);
        }
    }
}

struct Played(Child);

impl Played {
    fn new() -> Self {
        let mut program = Command::new(std::env::current_exe().unwrap());
        program.args(["a_window_in_front", "--exact", "--ignored"]);
        Self(program.stdout(Stdio::null()).spawn().unwrap())
    }
}

impl Drop for Played {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The recorder beside this test's program, as it is beside VANTA.
struct Beside(PathBuf);

impl Beside {
    fn new() -> Self {
        let mine = std::env::current_exe().unwrap();
        let beside = mine.with_file_name("vanta-capture.exe");
        let built = mine.parent().unwrap().with_file_name("vanta-capture.exe");
        std::fs::copy(built, &beside).unwrap();
        Self(beside)
    }
}

impl Drop for Beside {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// How many recorders run beside this test's program.
fn recorders() -> usize {
    let name = "vanta-capture.exe";
    let list = Command::new("tasklist")
        .args(["/fi", &format!("imagename eq {name}"), "/fo", "csv", "/nh"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&list.stdout).matches(name).count()
}

/// A made-up game's picture: a sky, a hill and a sun.
fn scene() -> vanta_ui::widgets::picture::Pixels {
    let (width, height) = (256u32, 144u32);
    let mut bgra = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let hill = 96.0 + 14.0 * (x as f32 / 30.0).sin();
            let far = (x as f32 - 190.0).hypot(y as f32 - 48.0);
            let px = if y as f32 > hill {
                [70, 110 + (y / 4) as u8, 60]
            } else if far < 18.0 {
                [150, 220, 250]
            } else {
                [200 - (y / 2) as u8, 130 + (y / 3) as u8, 70 + (y / 2) as u8]
            };
            bgra.extend([px[0], px[1], px[2], 255]);
        }
    }
    vanta_ui::widgets::picture::Pixels {
        width,
        height,
        bgra,
    }
}

/// Pictures of what is told, for the design gate: `VANTA_SHOTS=<folder>
/// cargo test -p vanta --test capture_host -- --ignored told`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn told_shots() {
    use vanta::home::capture_host::{Gone, Saved, Told};
    use vanta::recorder::Shown;
    use vanta::recycle::Binned;
    use vanta_capture::names::What;
    use vanta_capture::protocol::Event;
    use vanta_capture::sound::Voice;

    let dir = std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder");
    let _only = common::exclusive();
    for (language, theme) in [
        ("en", "dark"),
        ("ar", "light"),
        ("ar", "dark"),
        ("en", "light"),
    ] {
        let dir = dir.clone();
        let shots = move || {
            let look = format!("{language}-{theme}");
            let lab = Lab::new(&look, pages::capture(), capture_page::content(), |s| {
                s.language = language.into();
                s.appearance = theme.into();
                s.shortcuts.hold_recording = Shortcut::parse("Alt+F8");
            });
            let file = |name: &str, bytes: u64, picture: bool| Saved {
                path: format!(r"D:\Videos\VANTA\Ride\{name}.mp4").into(),
                bytes,
                picture: picture.then(scene),
            };
            let of = |shown| Told::Of(shown);
            let said = |event| Told::Of(Shown::Said(event));
            let sets = [
                vec![
                    of(Shown::Muted(Voice::Mic, true)),
                    said(Event::RecordingStarted("a.mp4".into())),
                    Told::Saved(What::Clip, file("a", 212 << 20, true)),
                ],
                vec![
                    of(Shown::ReplayOff),
                    Told::Away,
                    Told::Mended(file("b", 3_700 << 20, false)),
                ],
                vec![
                    said(Event::Full("a.mp4".into())),
                    said(Event::Error("replay buffer: gone".into())),
                    Told::Deleted(Box::new(Gone {
                        files: vec![Binned {
                            was: file("d", 0, false).path,
                            now: r"D:\$Recycle.Bin\$R1.mp4".into(),
                        }],
                        ..Gone::default()
                    })),
                ],
                vec![
                    Told::Copied(true),
                    Told::Trimmed(file("e", 96 << 20, true), false),
                    Told::NotTrimmed,
                ],
                vec![
                    said(Event::Held(true)),
                    said(Event::Marked(2)),
                    Told::Saved(What::Screenshot, file("c", 3 << 20, true)),
                ],
                vec![
                    said(Event::NotOver("webcam: gone".into())),
                    said(Event::Error("clipboard: gone".into())),
                    said(Event::Held(false)),
                ],
            ];
            for (i, set) in sets.iter().enumerate() {
                let s = lab.stored();
                for told in set {
                    let ui = Rc::clone(&lab.ui);
                    assert!(capture_host::show(&move || Ok(Rc::clone(&ui)), told, &s).unwrap());
                }
                wait(&lab.ui, 900);
                let host = toasts::host_window().unwrap().hwnd().unwrap();
                for popup in common::owned(host) {
                    let image = common::capture(popup, false).unwrap();
                    let name = format!("{dir}/told-{}-{look}.bmp", i + 1);
                    std::fs::write(name, image.bmp()).unwrap();
                }
                toasts::let_go();
                wait(&lab.ui, 200);
            }
        };
        std::thread::spawn(shots).join().unwrap();
    }
}

/// The app with its Capture page: its own window is what is recorded.
struct Host {
    lab: Lab,
    folder: PathBuf,
    _woken: mpsc::Receiver<()>,
}

impl Host {
    fn new(name: &str, keeps: bool) -> Self {
        let me = std::env::current_exe().unwrap();
        let lab = Lab::new(name, pages::capture(), capture_page::content(), |s| {
            s.capture_replay = keeps;
            s.capture_when = "apps".into();
            s.capture_apps = vec![me.to_string_lossy().into_owned()];
            s.capture_seconds = 15;
            s.capture_listen = "game".into();
            s.capture_mic = false;
            // Not where one's videos go, before the folder is set below.
            s.capture_folder = std::env::temp_dir().to_string_lossy().into_owned();
        });
        let folder = lab.dir.join("Clips");
        capture_files::set_folder(&folder);
        let (wakes, _woken) = mpsc::channel();
        capture_host::start(Box::new(move || {
            let _ = wakes.send(());
        }));
        Self {
            lab,
            folder,
            _woken,
        }
    }

    /// The app's thread is woken by its tray; here it looks for itself.
    fn until(&self, secs: u64, done: &dyn Fn() -> bool) -> bool {
        (0..secs * 20).any(|_| {
            wait(&self.lab.ui, 50);
            capture_host::arrived(&|| Ok(Rc::clone(&self.lab.ui))).unwrap();
            done()
        })
    }

    fn title(&self, t: &str) -> bool {
        says().is_some_and(|(_, m)| m.title == t)
    }

    fn press(&self, id: i32) -> bool {
        capture_host::shortcut(id, &|| Ok(Rc::clone(&self.lab.ui))).unwrap()
    }
}

fn state() -> State {
    recorder_host::status().state
}

/// The newest notice.
fn says() -> Option<(u64, vanta_ui::widgets::toast::Message)> {
    let toaster = toasts::toaster()?;
    let id = *toaster.showing().last()?;
    toaster.message(id).map(|m| (id, m))
}

#[test]
#[ignore = "records a small window; needs an encoder"]
fn native_the_replay_of_an_app_is_saved_by_its_key() {
    let _only = common::exclusive();
    let _beside = Beside::new();
    assert_eq!(recorders(), 0, "another recorder runs already");
    let host = Host::new("host", false);

    // Off, and its key says so and turns it on.
    assert!(host.until(2, &|| state() == State::Off));
    let save = capture_host::key_of(Action::SaveReplay).unwrap();
    assert!(host.press(save));
    assert!(host.until(5, &|| host.title("Nothing was saved")));
    let (id, m) = says().unwrap();
    assert_eq!(m.action.as_deref(), Some("Turn on"));
    toasts::toaster().unwrap().choose(id, 0);
    assert!(
        host.until(20, &|| state() == State::Waiting),
        "{:?}",
        state()
    );
    assert!(host.lab.stored().capture_replay);
    assert_eq!(recorders(), 0, "it waits without a recorder");

    // The app comes to the front.
    let app = Played::new();
    assert!(
        host.until(20, &|| state() == State::Keeping),
        "{:?}",
        state()
    );
    assert_eq!(recorders(), 1);
    wait(&host.lab.ui, 6000);
    assert!(host.press(save));
    assert!(host.until(20, &|| host.title("Clip saved")), "{:?}", says());
    let (id, m) = says().unwrap();
    eprintln!("{} ({})", m.title, m.line);
    let picture = m.picture.clone().expect("Windows has a picture of it");
    let middle = (picture.height / 2 * picture.width + picture.width / 2) as usize * 4;
    let px = &picture.bgra[middle..middle + 4];
    assert!(px[1] > 140 && px[0] < 60 && px[2] < 60, "green: {px:?}");
    // It is no part of the videos.
    let window = toasts::toaster().unwrap().hwnd().unwrap();
    let mut kind = 0;
    // SAFETY: a window of this thread, and a number of ours to fill.
    unsafe { GetWindowDisplayAffinity(window, &mut kind).unwrap() };
    assert_eq!(kind, WDA_EXCLUDEFROMCAPTURE.0);
    let shown = Rc::new(Cell::new(None));
    let (told, opened) = mpsc::channel();
    report::use_shower(Some(Arc::new(move |p: &std::path::Path| {
        let _ = told.send(p.to_path_buf());
    })));
    toasts::toaster().unwrap().choose(id, 0);
    assert!(host.until(5, &|| {
        shown.set(opened.try_recv().ok().map(|p| p.is_file()));
        shown.get().is_some()
    }));
    report::use_shower(None);
    assert_eq!(shown.get(), Some(true));

    // Muted by its key, and a recording beside the replay.
    let mute = capture_host::key_of(Action::MutePc).unwrap();
    assert!(host.press(mute));
    assert!(host.until(5, &|| host.title("The PC is muted in your videos")));
    assert!(recorder_host::status().muted[0]);
    let record = capture_host::key_of(Action::RecordVideo).unwrap();
    assert!(host.press(record));
    assert!(host.until(10, &|| host.title("Recording started")));
    assert_eq!(state(), State::Recording);
    wait(&host.lab.ui, 3000);
    assert!(host.press(record));
    assert!(host.until(20, &|| host.title("Recording saved")));
    assert_eq!(state(), State::Keeping);

    // The app is gone: its last moments can be saved for a minute, then the
    // recorder is gone too.
    drop(app);
    assert!(
        host.until(10, &|| state() == State::Paused),
        "{:?}",
        state()
    );
    assert!(host.press(save));
    assert!(host.until(20, &|| host.title("Clip saved")), "{:?}", says());
    assert!(
        host.until(70, &|| state() == State::Waiting),
        "{:?}",
        state()
    );
    assert!(host.until(20, &|| recorders() == 0));

    // A recording that VANTA's end cuts short is whole, and on the list.
    let app = Played::new();
    assert!(host.until(20, &|| state() == State::Keeping));
    assert!(host.press(record));
    assert!(host.until(10, &|| state() == State::Recording));
    wait(&host.lab.ui, 3000);
    recorder_host::stop();
    assert_eq!(recorders(), 0);
    drop(app);
    let list = std::fs::read_to_string(host.lab.dir.join(capture_files::LIST)).unwrap();
    let files = videos(&host.folder);
    assert_eq!(files.len(), 4, "two clips and two recordings");
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy();
        assert!(list.contains(&*name));
        assert!(std::fs::metadata(f).unwrap().len() > 10_000);
        assert!(vanta::thumbnail::of(f, 64).is_some(), "it plays");
    }
    // Their pictures are let go before the folder is.
    std::thread::sleep(Duration::from_millis(300));
}

/// What is done with a recording in the gallery's player, for real.
#[test]
#[ignore = "records a small window; needs an encoder"]
fn native_a_recording_is_cut_deleted_and_put_back() {
    let _only = common::exclusive();
    let _beside = Beside::new();
    assert_eq!(recorders(), 0, "another recorder runs already");
    let host = Host::new("player", true);
    let app = Played::new();
    assert!(
        host.until(20, &|| state() == State::Keeping),
        "{:?}",
        state()
    );
    let record = capture_host::key_of(Action::RecordVideo).unwrap();
    assert!(host.press(record));
    assert!(host.until(10, &|| state() == State::Recording));
    wait(&host.lab.ui, 6000);
    assert!(host.press(record));
    assert!(host.until(20, &|| host.title("Recording saved")));
    recorder_host::stop();
    drop(app);
    let files = videos(&host.folder);

    // In the gallery's player a part is cut out of the first, and is a file
    // of its own.
    gallery::place_at(Some(common::offscreen()));
    let clip = files.iter().min().unwrap();
    let long = |f: &std::path::Path| {
        let file = std::fs::File::open(f).unwrap();
        vanta_capture::movie::Movie::open(file).unwrap().long()
    };
    gallery::open(Some((clip, true))).unwrap();
    assert!(host.until(10, &|| gallery::player().is_some_and(|p| p.trims())));
    let window = gallery::window().unwrap();
    let timeline = gallery::player().unwrap().timeline().unwrap().clone();
    window.focus(Some(timeline.nodes()[1]), Some(true));
    key(&window, VK_RIGHT);
    let (from, to) = timeline.part().unwrap();
    press_in(&host, "Save the part");
    assert!(
        host.until(30, &|| host.title("The part is saved")),
        "{:?}",
        says()
    );
    gallery::close();
    wait(&host.lab.ui, 300);
    let list = std::fs::read_to_string(host.lab.dir.join(capture_files::LIST)).unwrap();
    let now = videos(&host.lab.dir.join("Clips"));
    let part = now.iter().find(|f| !files.contains(f)).unwrap().clone();
    assert!(list.contains(&*part.file_name().unwrap().to_string_lossy()));
    let off = (long(&part) - (to - from)).abs();
    assert!(off < 1_000_000, "a tenth of a second at most: {off}");

    // Deleted while it plays, it is in the Recycle Bin, and comes back.
    gallery::open(Some((&part, false))).unwrap();
    assert!(host.until(10, &|| gallery::player().is_some()));
    wait(&host.lab.ui, 1000);
    press_in(&host, "Delete");
    assert!(host.until(10, &|| host.title("Deleted")), "{:?}", says());
    assert!(!part.exists());
    toasts::toaster().unwrap().choose(says().unwrap().0, 0);
    assert!(host.until(10, &|| host.title("Put back")), "{:?}", says());
    assert!(part.is_file() && long(&part) > 0);
    gallery::close();
    gallery::place_at(None);
    std::thread::sleep(Duration::from_millis(300));
}

/// The videos in `folder` and in the folders in it.
fn videos(folder: &std::path::Path) -> Vec<PathBuf> {
    let all = std::fs::read_dir(folder).unwrap().flatten();
    all.flat_map(|f| match f.path() {
        f if f.is_dir() => videos(&f),
        f => vec![f],
    })
    .collect()
}

fn key(window: &vanta_ui::window::Window, vk: u16) {
    let hwnd = window.hwnd().unwrap();
    // SAFETY: a message to this thread's window, handled before the call
    // returns.
    unsafe { SendMessageW(hwnd, WM_KEYDOWN, Some(WPARAM(vk.into())), Some(LPARAM(1))) };
}

/// Enter on the button `name` of the gallery, once it is there: what was
/// asked of the window comes with its next turn.
fn press_in(host: &Host, name: &str) {
    let button = || {
        let of = gallery::snapshot()?.elements;
        let is =
            |e: &&vanta_ui::access::Element| e.access.role == Role::Button && e.access.name == name;
        of.iter().find(is).map(|e| e.access.node)
    };
    assert!(host.until(5, &|| button().is_some()), "no {name}");
    let window = gallery::window().unwrap();
    window.focus(button(), Some(true));
    key(&window, VK_RETURN);
}

/// "Test recording", of the page's own window: only the ring beside its
/// button moves there, and that is enough. Nothing of it is left.
#[test]
#[ignore = "records a small window; needs an encoder"]
fn native_a_test_recording_has_figures() {
    use vanta::home::capture_test::{self, Test};
    use vanta_capture::protocol::Options;
    use vanta_capture::source::Source;
    use vanta_core::settings::Settings;
    let _only = common::exclusive();
    let _beside = Beside::new();
    let lab = Lab::new("tested", pages::capture(), capture_page::content(), |s| {
        s.capture_folder = std::env::temp_dir().to_string_lossy().into_owned();
    });
    let window = lab.s.window().hwnd().unwrap();
    // SAFETY: this test's own window, where Windows draws it, and less than
    // half a screen.
    unsafe {
        let above = Some(HWND_TOPMOST);
        SetWindowPos(window, above, 60, 60, 1200, 800, SWP_NOACTIVATE).unwrap();
    }
    wait(&lab.ui, 300);
    lab.focus(lab.get(Role::Button, "Record 10 seconds").node);
    settle(&lab.ui);
    let folder = std::env::temp_dir().join(format!("vanta-tested-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let options = Options {
        source: Source::Window {
            handle: window.0 as isize,
            inside: false,
        },
        folder: folder.clone(),
        open: None,
        listen: None,
        mic: false,
        ..capture_host::wish(&Settings::default(), &[]).options
    };
    for less_motion in [false, true] {
        lab.ui.motion().force_reduced(Some(less_motion));
        capture_test::set(Test::Runs);
        let (told, came) = mpsc::channel();
        let options = options.clone();
        let begun = std::time::Instant::now();
        std::thread::spawn(move || told.send(recorder_host::test(&options)));
        let tested = (0..200).find_map(|_| {
            wait(&lab.ui, 100);
            came.try_recv().ok()
        });
        let tested = tested.expect("it ends").unwrap();
        capture_test::set(Test::Done(tested));
        settle(&lab.ui);
        let took = begun.elapsed().as_secs_f32();
        eprintln!("less motion {less_motion}: {tested:?} in {took:.1} s");
        let asked = tested.made.fps as f32;
        assert!((tested.video.fps - asked).abs() < asked * 0.1);
        assert!(tested.video.missed < 60);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0, "deleted");
    }
    capture_test::set(Test::Never);
    std::fs::remove_dir(folder).unwrap();
}
