//! `cargo xtask soak app [--hours <h>] [--exe <vanta.exe>] [--round <s>]
//! [--explorer <minutes>] [--sleep <minutes>] [--sound <minutes>]
//! [--out <file>]`: whether VANTA stays the same size through a day of use
//! (`08` R4: no crash, memory within 5 % after the first hour, handles and
//! drawing objects flat).
//!
//! VANTA runs as it was set. Every few minutes its window is opened, each of
//! its pages looked at through what a screen reader sees, the language
//! changed and changed back, and the window closed. Between two rounds other
//! windows come, move, hide and go; the screens go to sleep, Explorer starts
//! again and the sound devices leave and come back, each as often as asked
//! (0: never). VANTA is weighed at the end of every quiet part, when its
//! window has been closed for a while.
//!
//! It changes the PC it runs on: for the lab machine, or a PC nobody uses.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

/// What one program holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Held {
    pub private: u64,
    pub handles: u32,
    pub gdi: u32,
    pub user: u32,
}

/// All of them at one moment, by name.
#[derive(Debug, Clone, Default)]
pub struct Moment {
    pub seconds: u64,
    pub all: BTreeMap<String, Held>,
    /// Handles Windows' own parts have left in VANTA by now
    /// ([`EXPLORER_LEAVES`], [`SOUND_LEAVES`]).
    pub theirs: u32,
}

/// Handles left in a program for good, by Windows' own parts in it, each
/// time Explorer ends: its connection for UI Automation's events. A program
/// that does nothing but ask for the taskbar's events keeps as many, however
/// it lets go of them.
const EXPLORER_LEAVES: u32 = 5;
/// The same each time Windows' sound service starts again: the ports to the
/// one that ended. A program that does nothing but follow the default device
/// keeps as many.
const SOUND_LEAVES: u32 = 2;

/// When what is held has settled.
const SETTLED: u64 = 3600;
/// How far memory may go from that, in percent.
const NEAR: f64 = 5.0;

/// The verdict on each program, and whether all of it is what `08` asks.
pub fn verdict(all: &[Moment], ended: &[String]) -> (String, bool) {
    let mut says = String::new();
    let mut fine = ended.is_empty();
    let last = all.last().map_or(0, |m| m.seconds);
    let long = last >= 2 * SETTLED;
    if !long {
        says += "too short: an hour to settle and an hour to tell are the least\n";
        fine = false;
    }
    let begins = if long { SETTLED } else { 0 };
    // An hour of each, or half of what there is in a short run: the two
    // never lie over each other, or nothing could ever be told.
    let part = SETTLED.min((last - begins) / 2);
    let mut names: Vec<&String> = all.iter().flat_map(|m| m.all.keys()).collect();
    names.sort();
    names.dedup();
    for name in names {
        let of = |from: u64, to: u64| -> Vec<Held> {
            all.iter()
                .filter(|m| (from..=to).contains(&m.seconds))
                .filter_map(|m| {
                    let theirs = if name == "vanta.exe" { m.theirs } else { 0 };
                    m.all.get(name).map(|h| Held {
                        handles: h.handles.saturating_sub(theirs),
                        ..*h
                    })
                })
                .collect()
        };
        let (first, end) = (of(begins, begins + part), of(last - part, last));
        if first.is_empty() || end.is_empty() {
            // Only there for a while: a recorder, an installer.
            let _ = writeln!(says, "{name}: not there all the time");
            continue;
        }
        let mean = |some: &[Held], what: fn(&Held) -> f64| {
            some.iter().map(what).sum::<f64>() / some.len() as f64
        };
        let memory = |h: &Held| h.private as f64 / f64::from(1 << 20);
        let (was, is) = (mean(&first, memory), mean(&end, memory));
        let away = (is / was.max(0.1) - 1.0) * 100.0;
        // Half a megabyte is what one page of a small program weighs.
        let flat = away.abs() <= NEAR || (is - was).abs() < 0.5;
        let grown = |what: fn(&Held) -> f64| {
            let (was, is) = (mean(&first, what), mean(&end, what));
            (was, is, is - was <= (was * 0.01).max(3.0))
        };
        let handles = grown(|h| h.handles.into());
        let gdi = grown(|h| h.gdi.into());
        let user = grown(|h| h.user.into());
        let steady = handles.2 && gdi.2 && user.2;
        // The others are Windows' own: said, not judged.
        fine &= !name.starts_with("vanta") || flat && steady;
        let _ = writeln!(
            says,
            "{name}: {was:.1} to {is:.1} MB ({away:+.1} %) {}; handles {:.0} to {:.0}, GDI {:.0} to {:.0}, USER {:.0} to {:.0}: {}",
            if flat { "flat" } else { "NOT flat" },
            handles.0, handles.1, gdi.0, gdi.1, user.0, user.1,
            if steady { "steady" } else { "GROWING" },
        );
    }
    if let Some(theirs) = all.last().map(|m| m.theirs).filter(|n| *n > 0) {
        let _ = writeln!(
            says,
            "not counted in vanta.exe's handles: {theirs} that Windows' own parts keep of each Explorer and sound service that ended"
        );
    }
    for e in ended {
        let _ = writeln!(says, "ENDED: {e}");
    }
    (says, fine)
}

/// What the command line asked; the minutes are between two times, 0 never.
#[derive(Debug, PartialEq)]
pub struct Ask {
    pub seconds: u64,
    pub exe: PathBuf,
    /// Seconds from one round of the pages to the next.
    pub round: u64,
    pub explorer: u64,
    pub sleep: u64,
    pub sound: u64,
    pub out: Option<PathBuf>,
}

/// `args`: what follows `app`.
pub fn ask(args: &[String]) -> Result<Ask, String> {
    let mut a = Ask {
        seconds: 12 * 3600,
        exe: r"C:\Program Files\VANTA\vanta.exe".into(),
        round: 300,
        explorer: 0,
        sleep: 0,
        sound: 0,
        out: None,
    };
    let mut args = args.iter();
    while let Some(k) = args.next() {
        let v = args.next().ok_or_else(|| format!("{k} needs a value"))?;
        let number = || v.parse::<f64>().map_err(|_| format!("{k}: a number"));
        match k.as_str() {
            "--hours" => a.seconds = (number()? * 3600.0) as u64,
            "--exe" => a.exe = v.into(),
            "--round" => a.round = (number()? as u64).max(120),
            "--explorer" => a.explorer = number()? as u64 * 60,
            "--sleep" => a.sleep = number()? as u64 * 60,
            "--sound" => a.sound = number()? as u64 * 60,
            "--out" => a.out = Some(v.into()),
            _ => return Err(format!("{k}?")),
        }
    }
    Ok(a)
}

/// Whether something done every `every` seconds is due between two moments.
fn due(every: u64, before: u64, now: u64) -> bool {
    every > 0 && now / every > before / every
}

#[cfg(windows)]
pub fn run(ask: &Ask) -> Result<(), String> {
    win::run(ask)
}

#[cfg(not(windows))]
pub fn run(_: &Ask) -> Result<(), String> {
    Err("Windows only".into())
}

/// `allow(unsafe_code)`: windows of its own, what Windows knows of a
/// process, and Windows' accessibility tree.
#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::{due, verdict, Ask, Held, Moment, EXPLORER_LEAVES, SOUND_LEAVES};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    use windows::core::{w, Interface, Result as Win, HSTRING};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
    };
    use windows::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows::Win32::System::Threading::{
        GetGuiResources, GetProcessHandleCount, OpenProcess, GR_GDIOBJECTS, GR_USEROBJECTS,
        PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
    };
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// How long after its window went VANTA is weighed: it lets go of its
    /// pages after 30 s.
    const REST: Duration = Duration::from_secs(45);
    /// The window's own classes, in VANTA and here.
    const TITLE: &str = "VANTA";

    /// The programs that are weighed: ours, and those we are in.
    fn ours(name: &str) -> bool {
        let name = name.to_ascii_lowercase();
        name.starts_with("vanta") || name == "explorer.exe" || name == "audiodg.exe"
    }

    /// Each program of ours: its name and id.
    fn programs() -> Vec<(String, u32)> {
        let mut found = Vec::new();
        // SAFETY: a list made here, read with a structure of the size said.
        unsafe {
            let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return found;
            };
            let mut p = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(list, &mut p).is_ok();
            while more {
                let end = p.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&p.szExeFile[..end]);
                if ours(&name) {
                    found.push((name, p.th32ProcessID));
                }
                more = Process32NextW(list, &mut p).is_ok();
            }
            let _ = CloseHandle(list);
        }
        found
    }

    fn weigh(pid: u32) -> Win<Held> {
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let mut handles = 0;
        // SAFETY: a process opened and closed here, and structures of the
        // sizes said.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid)?;
            let p = (&raw mut memory).cast::<PROCESS_MEMORY_COUNTERS>();
            let got = GetProcessMemoryInfo(h, p, size)
                .and_then(|()| GetProcessHandleCount(h, &mut handles));
            let (gdi, user) = (
                GetGuiResources(h, GR_GDIOBJECTS),
                GetGuiResources(h, GR_USEROBJECTS),
            );
            let _ = CloseHandle(h);
            got.map(|()| Held {
                private: memory.PrivateUsage as u64,
                handles,
                gdi,
                user,
            })
        }
    }

    fn moment(seconds: u64) -> Moment {
        let mut m = Moment {
            seconds,
            ..Moment::default()
        };
        for (name, pid) in programs() {
            // A service's own is not ours to open without rights.
            let Ok(h) = weigh(pid) else { continue };
            let all = m.all.entry(name).or_default();
            all.private += h.private;
            all.handles += h.handles;
            all.gdi += h.gdi;
            all.user += h.user;
        }
        m
    }

    fn pid_of(name: &str) -> Option<u32> {
        let all = programs();
        all.iter().find(|(n, _)| n == name).map(|(_, pid)| *pid)
    }

    /// VANTA's window as a screen reader has it.
    struct Reader {
        uia: IUIAutomation,
        exe: std::path::PathBuf,
    }

    impl Reader {
        fn new(exe: &Path) -> Win<Self> {
            // SAFETY: this thread's COM, and an object of Windows' own.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                Ok(Self {
                    uia: CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?,
                    exe: exe.to_path_buf(),
                })
            }
        }

        /// The window: a second start opens the one there is.
        fn open(&self) -> Result<HWND, String> {
            // Were there none, this start would be the one that stays.
            let mut second = Command::new(&self.exe)
                .stdin(Stdio::null())
                .spawn()
                .map_err(|e| format!("{}: {e}", self.exe.display()))?;
            for _ in 0..100 {
                let _ = second.try_wait();
                if let Some(h) = window() {
                    return Ok(h);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err("its window did not open".into())
        }

        /// Everything of this kind in the window, by name.
        fn all(
            &self,
            hwnd: HWND,
            kind: UIA_CONTROLTYPE_ID,
        ) -> Win<Vec<(String, IUIAutomationElement)>> {
            // SAFETY: a live window, and Windows' own objects.
            unsafe {
                let root = self.uia.ElementFromHandle(hwnd)?;
                let is = self
                    .uia
                    .CreatePropertyCondition(UIA_ControlTypePropertyId, &kind.0.into())?;
                let found = root.FindAll(TreeScope_Descendants, &is)?;
                (0..found.Length()?)
                    .map(|i| {
                        let e = found.GetElement(i)?;
                        Ok((e.CurrentName().unwrap_or_default().to_string(), e))
                    })
                    .collect()
            }
        }

        fn press(e: &IUIAutomationElement) -> Win<()> {
            // SAFETY: a live element's own pattern.
            unsafe {
                if let Ok(p) = e.GetCurrentPattern(UIA_SelectionItemPatternId) {
                    return p.cast::<IUIAutomationSelectionItemPattern>()?.Select();
                }
                let p = e.GetCurrentPattern(UIA_InvokePatternId)?;
                p.cast::<IUIAutomationInvokePattern>()?.Invoke()
            }
        }

        /// Opens every page, and the language's other word and back on the
        /// page that has it; how many pages.
        fn round(&self) -> Result<usize, String> {
            let said = |e: windows::core::Error| e.to_string();
            let hwnd = self.open()?;
            std::thread::sleep(Duration::from_secs(2));
            let pages = self.all(hwnd, UIA_ListItemControlTypeId).map_err(said)?;
            let mut opened = 0;
            for (_, page) in &pages {
                if Self::press(page).is_ok() {
                    opened += 1;
                    std::thread::sleep(Duration::from_millis(1500));
                }
                self.languages(hwnd);
            }
            // SAFETY: VANTA's window.
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            for _ in 0..50 {
                if window().is_none() {
                    return if opened > 0 {
                        Ok(opened)
                    } else {
                        Err("no page opened".into())
                    };
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err("its window did not close".into())
        }

        /// On the page with the language: the other one, and back.
        fn languages(&self, hwnd: HWND) {
            let chosen = |e: &IUIAutomationElement| {
                // SAFETY: a live element's own pattern.
                unsafe {
                    e.GetCurrentPattern(UIA_SelectionItemPatternId)
                        .and_then(|p| p.cast::<IUIAutomationSelectionItemPattern>())
                        .and_then(|p| p.CurrentIsSelected())
                        .is_ok_and(|b| b.as_bool())
                }
            };
            let names = ["العربية", "English"];
            let all = |of: &Self| {
                of.all(hwnd, UIA_RadioButtonControlTypeId)
                    .unwrap_or_default()
            };
            let there = all(self);
            let of = |n: &str| there.iter().find(|(name, _)| name == n);
            let (Some(_), Some(_)) = (of(names[0]), of(names[1])) else {
                return;
            };
            // The one before them is "Automatic", by either name.
            let was = there
                .iter()
                .position(|(name, e)| chosen(e) && !name.is_empty())
                .unwrap_or(0);
            for name in names {
                // The page is made again in the other language.
                if let Some((_, e)) = all(self).iter().find(|(n, _)| n == name) {
                    let _ = Self::press(e);
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
            if let Some((_, e)) = all(self).get(was) {
                let _ = Self::press(e);
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }

    /// VANTA's settings window, where it is open.
    fn window() -> Option<HWND> {
        let pid = pid_of("vanta.exe")?;
        let title = HSTRING::from(TITLE);
        let mut last = None;
        loop {
            // SAFETY: a question to Windows; the names live through it.
            let found = unsafe { FindWindowExW(None, last, None, &title) }.ok()?;
            let mut of = 0;
            // SAFETY: a window Windows just gave, and an out pointer.
            let shown = unsafe {
                GetWindowThreadProcessId(found, Some(&mut of));
                IsWindowVisible(found).as_bool()
            };
            if of == pid && shown {
                return Some(found);
            }
            last = Some(found);
        }
    }

    extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: the message's own arguments.
        unsafe { DefWindowProcW(h, m, wp, lp) }
    }

    /// Other programs' windows, as far as a taskbar can tell: they come,
    /// move, hide, fill the screen and go.
    struct Others(Vec<HWND>, u32);

    impl Others {
        fn new() -> Self {
            let class = WNDCLASSW {
                lpfnWndProc: Some(proc),
                lpszClassName: w!("vanta-soak-other"),
                ..Default::default()
            };
            // SAFETY: a class of this program's.
            unsafe { RegisterClassW(&class) };
            Self(Vec::new(), 0)
        }

        fn step(&mut self) {
            self.1 = self.1.wrapping_add(1);
            let n = self.1;
            // SAFETY: windows of this thread, whose messages are served in
            // `rest`.
            unsafe {
                if self.0.len() < 4 {
                    let name = HSTRING::from(format!("Soak {n}"));
                    let at = 40 + (n as i32 % 9) * 50;
                    let made = CreateWindowExW(
                        WS_EX_NOACTIVATE | WS_EX_APPWINDOW,
                        w!("vanta-soak-other"),
                        &name,
                        WS_OVERLAPPEDWINDOW,
                        at,
                        at,
                        420,
                        260,
                        None,
                        None,
                        None,
                        None,
                    );
                    if let Ok(h) = made {
                        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                        self.0.push(h);
                    }
                    return;
                }
                let h = self.0[n as usize % 4];
                match n % 7 {
                    0 | 4 => {
                        let _ = ShowWindow(h, SW_SHOWMINNOACTIVE);
                    }
                    1 | 5 => {
                        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                    }
                    2 => {
                        let name = HSTRING::from(format!("Soak {n}, another name"));
                        let _ = SetWindowTextW(h, &name);
                    }
                    3 => {
                        let at = 60 + (n as i32 % 11) * 40;
                        let _ =
                            SetWindowPos(h, None, at, at, 500, 300, SWP_NOACTIVATE | SWP_NOZORDER);
                    }
                    _ => {
                        let _ = DestroyWindow(self.0.remove(n as usize % 4));
                    }
                }
            }
        }

        /// Serves the windows' messages for `long`.
        fn rest(long: Duration) {
            let end = Instant::now() + long;
            while Instant::now() < end {
                let mut m = MSG::default();
                // SAFETY: this thread's own messages.
                unsafe {
                    while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                        let _ = TranslateMessage(&m);
                        DispatchMessageW(&m);
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        /// The screens off for a while, then on by a hair's move of the
        /// pointer.
        fn screens_sleep(&self) {
            let Some(h) = self.0.first() else { return };
            const MONITOR: usize = 0xF170;
            // SAFETY: a message to a window of this thread; input of the
            // size said.
            unsafe {
                DefWindowProcW(*h, WM_SYSCOMMAND, WPARAM(MONITOR), LPARAM(2));
                Self::rest(Duration::from_secs(15));
                let by = |dx: i32| INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dwFlags: MOUSEEVENTF_MOVE,
                            ..Default::default()
                        },
                    },
                };
                SendInput(&[by(1), by(-1)], size_of::<INPUT>() as i32);
                DefWindowProcW(*h, WM_SYSCOMMAND, WPARAM(MONITOR), LPARAM(-1));
            }
        }
    }

    /// Explorer ends as in a crash; Windows starts it again, or this does.
    fn explorer_again() {
        let _ = Command::new("taskkill")
            .args(["/f", "/im", "explorer.exe"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        for _ in 0..10 {
            std::thread::sleep(Duration::from_secs(1));
            if pid_of("explorer.exe").is_some() {
                return;
            }
        }
        let _ = Command::new("explorer.exe").spawn();
    }

    /// Windows' sound service starts again: every device goes and comes
    /// back, in every program (rights are needed).
    fn sound_again() -> Result<(), String> {
        let done = Command::new("powershell")
            .args(["-NoProfile", "-Command", "Restart-Service -Force Audiosrv"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        match done {
            Ok(s) if s.success() => Ok(()),
            Ok(s) => Err(format!("the sound service: {s} (administrator?)")),
            Err(e) => Err(e.to_string()),
        }
    }

    fn line(m: &Moment, name: &str, h: &Held) -> String {
        format!(
            "{},{name},{},{},{},{}\n",
            m.seconds, h.private, h.handles, h.gdi, h.user
        )
    }

    pub fn run(ask: &Ask) -> Result<(), String> {
        let reader = Reader::new(&ask.exe).map_err(|e| e.to_string())?;
        if pid_of("vanta.exe").is_none() {
            return Err("VANTA is not running".into());
        }
        // SAFETY: this thread's own wish; it ends with the thread.
        unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED) };
        let mut others = Others::new();
        let begun = Instant::now();
        let (mut all, mut ended) = (Vec::new(), Vec::new());
        let mut lines = "seconds,program,private_bytes,handles,gdi,user\n".to_owned();
        let mut pid = pid_of("vanta.exe");
        let mut before = 0;
        let mut theirs = 0;
        loop {
            // Quiet for VANTA's window, not for its bar.
            let next = begun
                + Duration::from_secs((begun.elapsed().as_secs() / ask.round + 1) * ask.round);
            while Instant::now() + REST < next {
                others.step();
                Others::rest(Duration::from_secs(3));
            }
            Others::rest(next.saturating_duration_since(Instant::now()));
            let now = begun.elapsed().as_secs();
            let mut m = moment(now);
            m.theirs = theirs;
            for (name, h) in &m.all {
                lines += &line(&m, name, h);
            }
            all.push(m);
            if let Some(out) = &ask.out {
                std::fs::write(out, &lines).map_err(|e| format!("{}: {e}", out.display()))?;
            }
            let is = pid_of("vanta.exe");
            if is != pid {
                let at = format!("vanta.exe at {now} s ({pid:?}, now {is:?})");
                println!("{at}");
                ended.push(at);
                pid = is;
                theirs = 0;
            }
            if now >= ask.seconds {
                break;
            }
            match reader.round() {
                Ok(n) => println!("{now} s: {n} pages"),
                Err(e) => {
                    println!("{now} s: {e}");
                    ended.push(format!("the window at {now} s: {e}"));
                }
            }
            if due(ask.sleep, before, now) {
                println!("{now} s: the screens sleep");
                others.screens_sleep();
            }
            if due(ask.explorer, before, now) {
                println!("{now} s: Explorer starts again");
                explorer_again();
                theirs += EXPLORER_LEAVES;
            }
            if due(ask.sound, before, now) {
                let left = sound_again();
                println!("{now} s: the sound devices leave: {left:?}");
                if left.is_ok() {
                    theirs += SOUND_LEAVES;
                }
            }
            before = now;
        }
        let (says, fine) = verdict(&all, &ended);
        println!("{says}");
        if fine {
            Ok(())
        } else {
            Err("it does not stay as it was".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sample every five minutes, for `hours`.
    fn samples(hours: u64, of: impl Fn(f64) -> Held) -> Vec<Moment> {
        (1..=hours * 12)
            .map(|n| Moment {
                seconds: n * 300,
                all: [("vanta.exe".to_owned(), of(n as f64 / 12.0))].into(),
                theirs: 0,
            })
            .collect()
    }

    fn held(mb: f64, handles: u32, user: u32) -> Held {
        Held {
            private: (mb * 1_048_576.0) as u64,
            handles,
            gdi: 20,
            user,
        }
    }

    #[test]
    fn a_day_that_stays_is_told_from_one_that_grows() {
        // What the first hour takes is not counted.
        let fine = samples(12, |h| {
            held(30.0 + 8.0 * h.min(1.0), 740 + (h * 7.0) as u32 % 9, 60)
        });
        let (says, ok) = verdict(&fine, &[]);
        assert!(ok, "{says}");
        // A quarter of a megabyte an hour.
        let leaks = samples(12, |h| held(38.0 + h / 4.0, 740, 60));
        assert!(!verdict(&leaks, &[]).1);
        // A handle in twenty minutes; a window in two hours.
        assert!(
            !verdict(
                &samples(12, |h| held(38.0, 740 + (h * 3.0) as u32, 60)),
                &[]
            )
            .1
        );
        assert!(
            !verdict(
                &samples(12, |h| held(38.0, 740, 60 + (h / 2.0) as u32)),
                &[]
            )
            .1
        );
        // It ended once, and all else was as it should be.
        let (says, ok) = verdict(&fine, &["vanta.exe at 900 s".into()]);
        assert!(!ok && says.contains("ENDED"), "{says}");
        // Two hours: the half hour after the first against the last one.
        assert!(verdict(&samples(2, |_| held(38.0, 740, 60)), &[]).1);
        for grows in [
            samples(2, |h| held(38.0 + 6.0 * h, 740, 60)),
            samples(2, |h| held(38.0, 740 + (h * 30.0) as u32, 60)),
        ] {
            assert!(!verdict(&grows, &[]).1);
        }
        // An hour tells nothing.
        assert!(!verdict(&samples(1, |_| held(38.0, 740, 60)), &[]).1);
    }

    #[test]
    fn what_windows_own_parts_leave_is_told_apart() {
        let with = |more: u32| {
            let mut all = samples(12, |h| held(38.0, 740 + h as u32 * (5 + more), 60));
            for m in &mut all {
                m.theirs = (m.seconds / 3600) as u32 * EXPLORER_LEAVES;
            }
            verdict(&all, &[])
        };
        let (says, ok) = with(0);
        assert!(ok && says.contains("not counted"), "{says}");
        assert!(!with(3).1);
    }

    #[test]
    fn a_program_that_is_there_for_a_while_is_no_fault() {
        let mut all = samples(12, |_| held(38.0, 740, 60));
        for m in &mut all[40..50] {
            m.all.insert("vanta-capture.exe".into(), held(90.0, 500, 9));
        }
        // Explorer's own growth is not ours.
        for m in &mut all {
            let grows = held(100.0 + m.seconds as f64 / 360.0, 2000, 300);
            m.all.insert("explorer.exe".into(), grows);
        }
        let (says, ok) = verdict(&all, &[]);
        assert!(
            ok && says.contains("vanta-capture.exe: not there"),
            "{says}"
        );
    }

    #[test]
    fn what_is_due_is_done_once() {
        assert!(!due(0, 0, 10_000));
        assert!(!due(1800, 300, 1500));
        assert!(due(1800, 1500, 1800));
        assert!(!due(1800, 1800, 2100));
    }

    #[test]
    fn its_arguments_are_read() {
        let args = |line: &str| line.split(' ').map(String::from).collect::<Vec<_>>();
        let a = ask(&args("--hours 0.5 --explorer 30 --round 5 --out x.csv")).unwrap();
        assert_eq!(
            (a.seconds, a.explorer, a.sleep, a.round),
            (1800, 1800, 0, 120)
        );
        assert_eq!(a.out, Some("x.csv".into()));
        assert!(ask(&args("--hours")).is_err());
        assert!(ask(&args("--days 3")).is_err());
    }
}
