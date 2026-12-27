//! `cargo xtask soak capture [--hours <h>] [--every <s>] [--length <s>]
//! [--mbit <n>] [--drive <folder>] [--saves <minutes>] [--recorder <exe>]
//! [--out <file>]`: whether the recorder stays the same size while a replay is
//! armed (`05` C5: private bytes within 3 % after the first 10 minutes, no
//! handle more).
//!
//! What it records is a small window of its own in the corner of the main
//! screen, whose picture is new all over in every frame, at a bitrate that
//! stays (20 Mbit/s), so that the replay is as large at any time. Without `--drive` the replay is in
//! memory, with the PC's sound and the microphone, and nothing of it is
//! ever written. With `--saves` or `--drive` only that window's own sound
//! is listened to: none. Clips that are saved are deleted at once.
//!
//! Every minute a line goes to `--out` (CSV); the verdict is printed.

use std::fmt::Write as _;
use std::path::PathBuf;

/// What a process has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Has {
    seconds: u64,
    private: u64,
    handles: u32,
    /// Windows' drawing and window objects.
    objects: u32,
    threads: u32,
}

/// What the replay needs to be full, and Windows to have settled.
const WARM: u64 = 600;
/// How far private bytes may go from what they were then, in percent.
const FLAT: f64 = 3.0;
/// How long after that it takes to tell whether the handles grow.
const TELLS: u64 = 3600;

/// What the samples come to: the verdict, and whether it is what `05` asks
/// (else why not).
fn verdict(all: &[Has]) -> (String, Result<(), &'static str>) {
    let warm: Vec<&Has> = all.iter().filter(|h| h.seconds >= WARM).collect();
    let (Some(first), Some(last)) = (warm.first(), warm.last()) else {
        return (
            "too short: nothing after the first 10 minutes".into(),
            Err("too short to tell anything"),
        );
    };
    let range = |of: fn(&Has) -> u64| {
        let all = warm.iter().map(|h| of(h));
        (all.clone().min().unwrap_or(0), all.max().unwrap_or(0))
    };
    let away = |v: u64| (v as f64 / first.private as f64 - 1.0) * 100.0;
    let (least, most) = range(|h| h.private);
    let flat = away(least) >= -FLAT && away(most) <= FLAT;
    // What the end held against the beginning, an hour of each or a third
    // of a shorter run (never the same samples): threads of Windows' own
    // come and go, and take a handle or two with them.
    let span = last.seconds - first.seconds;
    let part = (span / 3).min(3600);
    let mean = |from: u64| {
        let some: Vec<u32> = warm
            .iter()
            .filter(|h| (from..=from + part).contains(&h.seconds))
            .map(|h| h.handles)
            .collect();
        some.iter().sum::<u32>() as f64 / some.len().max(1) as f64
    };
    let grown = mean(last.seconds - part) - mean(first.seconds);
    let told = span >= TELLS;
    let steady = grown.abs() < 2.0;
    let mb = |b: u64| b as f64 / f64::from(1 << 20);
    let mut says = String::new();
    let (h0, h1) = range(|h| h.handles.into());
    let (o0, o1) = range(|h| h.objects.into());
    let (t0, t1) = range(|h| h.threads.into());
    let _ = writeln!(
        says,
        "private bytes: {:.1} MB after 10 minutes, {:.1} to {:.1} since ({:+.2} % to {:+.2} %), {:.1} at the end: {}",
        mb(first.private), mb(least), mb(most), away(least), away(most), mb(last.private),
        if flat { "flat" } else { "NOT flat" }
    );
    let _ = writeln!(
        says,
        "handles: {} after 10 minutes, {h0} to {h1} since, {} at the end, {grown:+.2} from the first {} minutes to the last: {}",
        first.handles, last.handles, part / 60,
        match (told, steady) {
            (false, _) => "too short to tell (an hour after the first 10 minutes does)",
            (true, true) => "steady",
            (true, false) => "NOT steady",
        }
    );
    let _ = write!(
        says,
        "drawing and window objects: {o0} to {o1}; threads: {t0} to {t1}"
    );
    let fine = if !flat || (told && !steady) {
        Err("it does not stay as it was")
    } else if !told {
        Err("too short to tell whether the handles grow")
    } else {
        Ok(())
    };
    (says, fine)
}

/// What the command line asked.
#[derive(Debug, PartialEq)]
struct Ask {
    seconds: u64,
    every: u64,
    length: u32,
    mbit: u32,
    drive: Option<PathBuf>,
    /// Minutes between two clips; 0: none.
    saves: u64,
    recorder: PathBuf,
    out: Option<PathBuf>,
}

fn ask(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask {
        seconds: 6 * 3600,
        every: 60,
        length: 180,
        mbit: 20,
        drive: None,
        saves: 0,
        recorder: "target/release/vanta-capture.exe".into(),
        out: None,
    };
    let mut args = args.iter();
    if args.next().map(String::as_str) != Some("capture") {
        return Err("soak what? (capture, app)".into());
    }
    while let Some(k) = args.next() {
        let v = args.next().ok_or_else(|| format!("{k} needs a value"))?;
        let number = || v.parse::<f64>().map_err(|_| format!("{k}: a number"));
        match k.as_str() {
            "--hours" => a.seconds = (number()? * 3600.0) as u64,
            "--every" => a.every = (number()? as u64).max(1),
            "--length" => a.length = number()? as u32,
            "--mbit" => a.mbit = number()? as u32,
            "--saves" => a.saves = number()? as u64,
            "--drive" => a.drive = Some(v.into()),
            "--recorder" => a.recorder = v.into(),
            "--out" => a.out = Some(v.into()),
            _ => return Err(format!("{k}?")),
        }
    }
    Ok(a)
}

#[cfg(not(windows))]
pub fn task_soak(_: &[String]) -> Result<(), String> {
    Err("Windows only".into())
}

#[cfg(windows)]
pub fn task_soak(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) == Some("app") {
        return crate::soak_app::run(&crate::soak_app::ask(&args[1..])?);
    }
    win::run(&ask(args)?)
}

/// `allow(unsafe_code)`: a window, and what Windows knows of a process.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::{verdict, Ask, Has};
    use std::io::{BufRead, BufReader, Write};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::process::{Child, ChildStdin, Command as Process, Stdio};
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use vanta_capture::codec::{Rate, Video};
    use vanta_capture::listen::Listen;
    use vanta_capture::protocol::{Command, Event, Keep, Options};
    use vanta_capture::source::Source;
    use windows::core::w;
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        GetDC, ReleaseDC, StretchDIBits, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, SRCCOPY,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::{
        GetGuiResources, GetProcessHandleCount, GR_GDIOBJECTS, GR_USEROBJECTS,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// The window, pixels, and the coloured squares in it.
    const SIZE: (i32, i32) = (480, 270);
    const SQUARES: (i32, i32) = (32, 18);

    /// Fills the window with squares of any colour, others each time.
    fn paint(hwnd: HWND, seed: &mut u32) {
        let mut pixels = [0u32; (SQUARES.0 * SQUARES.1) as usize];
        for p in &mut pixels {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 17;
            *seed ^= *seed << 5;
            *p = *seed & 0xFF_FFFF;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SQUARES.0,
                biHeight: SQUARES.1,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: this thread's window, and pixels of the size said.
        unsafe {
            let dc = GetDC(Some(hwnd));
            let (from, bits) = (Some(pixels.as_ptr().cast()), DIB_RGB_COLORS);
            let ((w, h), (sw, sh)) = (SIZE, SQUARES);
            StretchDIBits(dc, 0, 0, w, h, 0, 0, sw, sh, from, &info, bits, SRCCOPY);
            ReleaseDC(Some(hwnd), dc);
        }
    }

    extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: the message's own arguments.
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }

    /// The window, on a thread of its own until this program ends.
    fn window() -> Result<isize, String> {
        let (tell, told) = mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: a class and a window of this thread, whose messages
            // are served here.
            unsafe {
                let class = WNDCLASSW {
                    lpfnWndProc: Some(proc),
                    lpszClassName: w!("vanta-soak"),
                    ..Default::default()
                };
                RegisterClassW(&class);
                let mut area = RECT::default();
                let work = Some((&raw mut area).cast());
                let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, work, Default::default());
                let kind = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
                let (class, name) = (w!("vanta-soak"), w!("VANTA soak"));
                let (x, y, (w, h)) = (area.left, area.bottom - SIZE.1, SIZE);
                let made = CreateWindowExW(
                    kind, class, name, WS_POPUP, x, y, w, h, None, None, None, None,
                );
                let hwnd = match made {
                    Ok(hwnd) => hwnd,
                    Err(e) => {
                        let _ = tell.send(Err(e.to_string()));
                        return;
                    }
                };
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                // The screen stays on while this thread is there.
                SetThreadExecutionState(ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED);
                SetTimer(Some(hwnd), 1, 15, None);
                let _ = tell.send(Ok(hwnd.0 as isize));
                let mut seed = 0x9E37_79B9;
                let mut m = MSG::default();
                while GetMessageW(&mut m, None, 0, 0).as_bool() {
                    if m.message == WM_TIMER {
                        paint(hwnd, &mut seed);
                    }
                    DispatchMessageW(&m);
                }
            }
        });
        told.recv().map_err(|e| e.to_string())?
    }

    /// How many threads the process `pid` has.
    fn threads(pid: u32) -> u32 {
        // SAFETY: a list made here, read with a structure of the size said.
        unsafe {
            let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return 0;
            };
            let mut p = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(list, &mut p).is_ok();
            let mut n = 0;
            while more {
                if p.th32ProcessID == pid {
                    n = p.cntThreads;
                    break;
                }
                more = Process32NextW(list, &mut p).is_ok();
            }
            let _ = windows::Win32::Foundation::CloseHandle(list);
            n
        }
    }

    fn look(child: &Child, seconds: u64) -> Result<Has, String> {
        let h = HANDLE(child.as_raw_handle());
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let mut handles = 0;
        // SAFETY: a process of ours, and structures of the sizes said.
        unsafe {
            let p = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
            GetProcessMemoryInfo(h, p, size).map_err(|e| e.to_string())?;
            GetProcessHandleCount(h, &mut handles).map_err(|e| e.to_string())?;
            Ok(Has {
                seconds,
                private: memory.PrivateUsage as u64,
                handles,
                objects: GetGuiResources(h, GR_GDIOBJECTS) + GetGuiResources(h, GR_USEROBJECTS),
                threads: threads(child.id()),
            })
        }
    }

    /// The recorder, which is ended with this whatever becomes of it.
    struct Recorder {
        child: Child,
        to: ChildStdin,
        says: mpsc::Receiver<Event>,
    }

    impl Recorder {
        fn new(exe: &Path, options: &Options) -> Result<Self, String> {
            let mut child = Process::new(exe)
                .args(options.args())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("{}: {e}", exe.display()))?;
            let (tell, says) = mpsc::channel();
            let out = child.stdout.take().ok_or("no output")?;
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    if let Some(event) = Event::parse(&line) {
                        let _ = tell.send(event);
                    }
                }
            });
            let to = child.stdin.take().ok_or("no input")?;
            Ok(Self { child, to, says })
        }

        fn say(&mut self, command: &Command) -> Result<(), String> {
            writeln!(self.to, "{}", command.line()).map_err(|e| e.to_string())
        }
    }

    impl Drop for Recorder {
        fn drop(&mut self) {
            let _ = self.say(&Command::Quit);
            for _ in 0..200 {
                if !matches!(self.child.try_wait(), Ok(None)) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = self.child.kill();
        }
    }

    pub fn run(ask: &Ask) -> Result<(), String> {
        // Six hours beside somebody's work: it ends, and the recorder with
        // it, when the desktop hangs.
        crate::desktop_guard::start();
        let clips = std::env::temp_dir().join(format!("vanta-soak-{}", std::process::id()));
        std::fs::create_dir_all(&clips).map_err(|e| e.to_string())?;
        // Nothing heard is written, not for a moment.
        let writes = ask.drive.is_some() || ask.saves > 0;
        let handle = window()?;
        let options = Options {
            source: Source::Window {
                handle,
                inside: true,
            },
            seconds: ask.length,
            video: Video {
                rate: Rate::Constant(ask.mbit * 1_000_000),
                ..Video::default()
            },
            listen: Some(if writes {
                Listen::Game
            } else {
                Listen::Everything
            }),
            mic: !writes,
            folder: clips.clone(),
            buffer: ask.drive.clone(),
            keep: if ask.drive.is_some() {
                Keep::Drive
            } else {
                Keep::Memory
            },
            memory_mb: 4096,
            ..Options::default()
        };
        let mut recorder = Recorder::new(&ask.recorder, &options)?;
        let result = watch(ask, &mut recorder);
        drop(recorder);
        let _ = std::fs::remove_dir_all(&clips);
        result
    }

    fn watch(ask: &Ask, recorder: &mut Recorder) -> Result<(), String> {
        let ready = recorder.says.recv_timeout(Duration::from_secs(30));
        match ready {
            Ok(Event::Ready(r)) => println!(
                "{} × {} at {}, {} s in {}, about {:.1} Mbit/s, {} sound tracks",
                r.width,
                r.height,
                r.fps,
                r.seconds,
                if r.memory { "memory" } else { "files" },
                f64::from(r.bitrate) / 1e6,
                r.tracks
            ),
            other => return Err(format!("the recorder did not begin: {other:?}")),
        }
        let mut lines = "seconds,private_bytes,handles,objects,threads\n".to_owned();
        let mut all = Vec::new();
        let begun = Instant::now();
        let mut clips = 0u64;
        loop {
            let seconds = begun.elapsed().as_secs();
            let has = look(&recorder.child, seconds)?;
            lines += &format!(
                "{},{},{},{},{}\n",
                has.seconds, has.private, has.handles, has.objects, has.threads
            );
            all.push(has);
            if let Some(out) = &ask.out {
                std::fs::write(out, &lines).map_err(|e| format!("{}: {e}", out.display()))?;
            }
            if seconds >= ask.seconds {
                break;
            }
            if ask.saves > 0 && seconds / 60 >= (clips + 1) * ask.saves {
                clips += 1;
                recorder.say(&Command::Save(None))?;
            }
            let next = begun + Duration::from_secs((seconds / ask.every + 1) * ask.every);
            while let Some(left) = next.checked_duration_since(Instant::now()) {
                match recorder.says.recv_timeout(left) {
                    Ok(Event::Saved(clip)) => {
                        let size = std::fs::metadata(&clip).map(|m| m.len()).unwrap_or(0);
                        println!("clip {clips}: {:.1} MB", size as f64 / f64::from(1 << 20));
                        std::fs::remove_file(&clip).map_err(|e| e.to_string())?;
                    }
                    Ok(Event::Missing(voice, _)) => println!("not recorded: {}", voice.word()),
                    Ok(other) => return Err(format!("the recorder says {other:?}")),
                    Err(mpsc::RecvTimeoutError::Timeout) => break,
                    Err(e) => return Err(format!("the recorder ended: {e}")),
                }
            }
        }
        let (says, fine) = verdict(&all);
        println!("{says}");
        fine.map_err(str::to_owned)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn samples(change: impl Fn(u64) -> (u64, u32)) -> Vec<Has> {
        let one = |minute: u64| {
            let (private, handles) = change(minute);
            Has {
                seconds: minute * 60,
                private,
                handles,
                ..Has::default()
            }
        };
        (0..=360).map(one).collect()
    }

    #[test]
    fn what_stays_is_told_from_what_grows() {
        let mb = 1 << 20;
        // Growing is what the first minutes are for.
        let filled = samples(|m| (400 * mb + (m.min(9) + m % 3) * mb, 500 + (m % 2) as u32));
        let (says, fine) = verdict(&filled);
        assert!(fine.is_ok(), "{says}");
        // A megabyte in ten minutes.
        let more = samples(|m| (400 * mb + m * mb / 10, 500));
        assert!(verdict(&more).1.is_err());
        // A handle in an hour.
        let more = samples(|m| (400 * mb, 500 + (m / 60) as u32));
        assert!(verdict(&more).1.is_err());
        assert!(verdict(&filled[..9]).1.is_err(), "too short");
    }

    /// A shorter run: its beginning and its end are never the same samples,
    /// and one too short for that says so.
    #[test]
    fn a_short_run_says_what_it_cannot_tell() {
        let mb = 1 << 20;
        let grows = samples(|m| (400 * mb, 500 + (m / 10) as u32));
        let (says, fine) = verdict(&grows[..=90]);
        assert!(fine.is_err() && says.contains("NOT steady"), "{says}");
        let (says, fine) = verdict(&grows[..=40]);
        assert!(fine.is_err() && says.contains("too short"), "{says}");
        let stays = samples(|_| (400 * mb, 500));
        assert!(verdict(&stays[..=90]).1.is_ok());
        assert!(verdict(&stays[..=40]).1.is_err(), "not told");
    }

    #[test]
    fn arguments_are_read() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let a = ask(&args("capture --hours 0.5 --saves 10 --drive D:/x")).unwrap();
        assert_eq!((a.seconds, a.saves, a.length), (1800, 10, 180));
        assert_eq!(a.drive, Some("D:/x".into()));
        assert!(ask(&args("sound")).is_err());
        assert!(ask(&args("capture --hours")).is_err());
        assert!(ask(&args("capture --hours x")).is_err());
    }
}
