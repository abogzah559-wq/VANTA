//! VANTA's panel of small tools: a search box that also does sums, the
//! clipboard's history, what comes next in the calendar, prayer times,
//! drives to remove, screen brightness, screen time, Wi-Fi and Bluetooth,
//! hidden tray icons, a shelf for files, notes, world clocks, a focus timer
//! and virtual desktops.
//!
//! Each piece is switched on by itself. A piece that is off does nothing at
//! all, and one that is on works only while the panel is open — but for the
//! two that must listen to be of use (the clipboard's history and screen
//! time), which sleep until Windows tells them something.
//!
//! The pieces' idea follows Lucent (MIT, © Ayoub-Yone); written for VANTA.

pub mod calc;
pub mod calendar;
pub mod clipboard;
pub mod desktops;
pub mod ics;
pub mod launcher;
pub mod prayer;
pub mod radios;
pub mod screen_time;
pub mod shelf;
pub mod timer;
pub mod tray_icons;
pub mod usb;
pub mod world;

use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

/// A piece of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Search,
    Toggles,
    Brightness,
    Calendar,
    Prayer,
    World,
    Timer,
    Clipboard,
    Notes,
    Shelf,
    Usb,
    ScreenTime,
    Tray,
    Desktops,
}

impl Kind {
    /// Every piece, in the order the panel shows them.
    pub const ALL: [Kind; 14] = [
        Kind::Search,
        Kind::Toggles,
        Kind::Brightness,
        Kind::Calendar,
        Kind::Prayer,
        Kind::World,
        Kind::Timer,
        Kind::Clipboard,
        Kind::Notes,
        Kind::Shelf,
        Kind::Usb,
        Kind::ScreenTime,
        Kind::Tray,
        Kind::Desktops,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Search => "Search and calculator",
            Kind::Toggles => "Wi-Fi and Bluetooth",
            Kind::Brightness => "Screen brightness",
            Kind::Calendar => "Calendar",
            Kind::Prayer => "Prayer times",
            Kind::World => "World clocks",
            Kind::Timer => "Focus timer and stopwatch",
            Kind::Clipboard => "Clipboard history",
            Kind::Notes => "Quick notes",
            Kind::Shelf => "File shelf",
            Kind::Usb => "Eject drives",
            Kind::ScreenTime => "Screen time",
            Kind::Tray => "Hidden tray icons",
            Kind::Desktops => "Virtual desktops",
        }
    }

    pub fn about(self) -> &'static str {
        match self {
            Kind::Search => "Find and open an app, or type a sum for its answer",
            Kind::Toggles => "Switch the radios on and off",
            Kind::Brightness => "A slider for each screen that allows it",
            Kind::Calendar => "What comes next, from a calendar file or link",
            Kind::Prayer => "Today's times for the weather's city, worked out on this PC",
            Kind::World => "The time in the cities you choose",
            Kind::Timer => "Work and break rounds, and a stopwatch",
            Kind::Clipboard => {
                "The last things copied, kept until VANTA closes; password managers are left out"
            }
            Kind::Notes => "A page to jot on, saved as you type",
            Kind::Shelf => "Hold files here and drag them out where they are wanted",
            Kind::Usb => "Remove a USB drive safely",
            Kind::ScreenTime => "How long each app was in front today, kept on this PC",
            Kind::Tray => "The icons Windows tucks behind the arrow, and which to keep out",
            Kind::Desktops => "Move between desktops and add one",
        }
    }

    /// Listens while the panel is closed (it sleeps until Windows says
    /// something): said beside the option.
    pub fn listens(self) -> bool {
        matches!(self, Kind::Clipboard | Kind::ScreenTime)
    }
}

/// What is chosen, kept in `widgets.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The panel as a whole: off, its shortcut isn't even taken.
    pub on: bool,
    /// The pieces switched on.
    #[serde(deserialize_with = "known_pieces")]
    pub pieces: Vec<Kind>,
    pub notes: String,
    /// World clocks: cities by name.
    pub cities: Vec<String>,
    /// A calendar file's path, or a link to one.
    pub calendar: String,
    pub prayer: prayer::Method,
    pub hanafi: bool,
    /// The focus timer's minutes: work, break, long break.
    pub focus: [u32; 3],
    /// The shelf's files.
    pub shelf: Vec<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            // Its key works from the first day; none of these pieces
            // listens to anything while it is closed.
            on: true,
            pieces: vec![
                Kind::Search,
                Kind::Toggles,
                Kind::Brightness,
                Kind::World,
                Kind::Timer,
                Kind::Notes,
            ],
            notes: String::new(),
            cities: vec!["Makkah".into(), "London".into(), "New York".into()],
            calendar: String::new(),
            prayer: prayer::Method::default(),
            hanafi: false,
            focus: [25, 5, 15],
            shelf: Vec::new(),
        }
    }
}

/// The longest note kept, and the most files on the shelf and cities.
pub const NOTES_MAX: usize = 20_000;
pub const SHELF_MAX: usize = 24;
pub const CITIES_MAX: usize = 6;

impl Saved {
    pub fn has(&self, kind: Kind) -> bool {
        self.on && self.pieces.contains(&kind)
    }

    /// Switches a piece on or off, keeping the panel's order.
    pub fn put(&mut self, kind: Kind, on: bool) {
        self.pieces.retain(|k| *k != kind);
        if on {
            self.pieces.push(kind);
        }
        self.pieces
            .sort_by_key(|k| Kind::ALL.iter().position(|a| a == k));
    }

    /// The pieces shown, in the panel's order.
    pub fn shown(&self) -> Vec<Kind> {
        Kind::ALL
            .into_iter()
            .filter(|k| self.pieces.contains(k))
            .collect()
    }

    /// Whatever a file held, within what the panel can show.
    fn tidy(mut self) -> Self {
        self.pieces = self.shown();
        if self.notes.len() > NOTES_MAX {
            let mut end = NOTES_MAX;
            while !self.notes.is_char_boundary(end) {
                end -= 1;
            }
            self.notes.truncate(end);
        }
        self.cities.retain(|c| world::find(c).is_some());
        self.cities.dedup();
        self.cities.truncate(CITIES_MAX);
        self.shelf.truncate(SHELF_MAX);
        self.focus = [
            self.focus[0].clamp(1, 180),
            self.focus[1].clamp(1, 60),
            self.focus[2].clamp(1, 90),
        ];
        self
    }
}

fn dir() -> Option<std::path::PathBuf> {
    vanta_core::paths::data_dir()
}

pub(crate) fn read<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    read_from(&dir()?.join(name))
}

/// What the file at `path` holds. One that does not read is copied beside
/// itself first (`….bad`): the next save writes over it, and it may hold
/// the user's notes.
fn read_from<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    /// Another program (a backup) may have it open for a moment.
    const TRIES: u32 = 5;
    for i in 0..TRIES {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        match std::fs::read(path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(value) => return Some(value),
                Err(e) => {
                    crate::log::error("widgets", &format!("a file does not read: {e}"));
                    let mut beside = path.as_os_str().to_owned();
                    beside.push(".bad");
                    if let Err(e) = std::fs::write(beside, bytes) {
                        crate::log::error("widgets", &e);
                    }
                    return None;
                }
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            Err(e) if i + 1 == TRIES => crate::log::error("widgets", &e),
            Err(_) => {}
        }
    }
    None
}

pub(crate) fn write<T: Serialize>(name: &str, value: &T) {
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    let written = serde_json::to_vec_pretty(value)
        .map_err(std::io::Error::other)
        .and_then(|bytes| vanta_core::settings::write_whole(dir.join(name), bytes));
    if let Err(e) = written {
        crate::log::error("widgets", &e);
    }
}

/// The pieces a file names; one that this version does not know is passed
/// over, and does not take the rest (the notes) with it.
fn known_pieces<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Kind>, D::Error> {
    let named = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(named
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

const FILE: &str = "widgets.json";
static NOW: Mutex<Option<Saved>> = Mutex::new(None);

/// What is chosen now.
pub fn current() -> Saved {
    NOW.lock_safe()
        .get_or_insert_with(|| read::<Saved>(FILE).unwrap_or_default().tidy())
        .clone()
}

/// Saves the choice and the listeners follow, the shortcut left to the
/// caller: whether the panel was switched on or off.
pub fn save(saved: &Saved) -> bool {
    let saved = saved.clone().tidy();
    let before = current();
    if before == saved {
        return false;
    }
    write(FILE, &saved);
    *NOW.lock_safe() = Some(saved.clone());
    follow(&saved);
    before.on != saved.on
}

/// Starts (or stops) what listens, as the choice says. Called once when
/// VANTA starts and after every change.
pub fn follow(saved: &Saved) {
    watch::screen_time(saved.has(Kind::ScreenTime));
    if !saved.has(Kind::Search) {
        launcher::forget();
    }
    if !saved.has(Kind::Calendar) {
        calendar::forget();
    }
    clipboard::listen(saved.has(Kind::Clipboard));
}

/// Screen time's link to the hub.
pub mod watch {
    use super::screen_time::{Day, Tally};
    use crate::lock_ext::LockSafe;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, Once};
    use std::time::{Duration, Instant};

    const FILE: &str = "screen-time.json";
    static ON: AtomicBool = AtomicBool::new(false);
    static TALLY: Mutex<Option<(Tally, Instant)>> = Mutex::new(None);
    /// The count is written to its file this often at most, and as VANTA
    /// quits.
    const SAVE_EVERY: Duration = Duration::from_secs(600);
    /// While it counts, it looks this often: the time without the keyboard
    /// and the mouse is known only as it passes.
    const LOOK_EVERY: Duration = Duration::from_secs(60);
    /// What is in front while nobody is signed in.
    const NOT_APPS: [&str; 2] = ["lockapp.exe", "logonui.exe"];

    fn today() -> String {
        chrono::Local::now().format("%Y-%m-%d").to_string()
    }

    fn idle() -> Duration {
        #[cfg(windows)]
        {
            Duration::from_millis(u64::from(crate::win_opacity::input_idle_ms()))
        }
        #[cfg(not(windows))]
        Duration::ZERO
    }

    /// The window in front may have changed: the time since the last look
    /// is counted. `save` writes the file now.
    fn look(save: bool) {
        if !ON.load(Ordering::Relaxed) {
            return;
        }
        let exe = front_exe();
        let now = Instant::now();
        let mut tally = TALLY.lock_safe();
        let (tally, saved_at) = tally.get_or_insert_with(|| {
            let days: Vec<Day> = super::read(FILE).unwrap_or_default();
            (Tally::from_days(days), now)
        });
        tally.switch(&exe, now, idle(), &today());
        if save || now.duration_since(*saved_at) > SAVE_EVERY {
            super::write(FILE, &tally.days);
            *saved_at = now;
        }
    }

    /// The program in front's file name, lower case (empty when none).
    fn front_exe() -> String {
        #[cfg(windows)]
        {
            let exe = front::exe();
            if NOT_APPS.contains(&exe.as_str()) {
                return String::new();
            }
            exe
        }
        #[cfg(not(windows))]
        String::new()
    }

    /// Counts from now on, or stops and forgets who was in front.
    pub fn screen_time(on: bool) {
        static HOOKED: Once = Once::new();
        if on {
            // Told by Windows when the window in front changes; the call
            // does nothing while this is off.
            #[cfg(windows)]
            HOOKED.call_once(|| front::watch(|| look(false)));
            #[cfg(not(windows))]
            HOOKED.call_once(|| ());
        }
        let was = ON.swap(on, Ordering::Relaxed);
        #[cfg(windows)]
        if on != was {
            front::tick(on);
        }
        if on && !was {
            look(false);
        } else if !on && was {
            if let Some((tally, _)) = TALLY.lock_safe().as_mut() {
                tally.stop();
                super::write(FILE, &tally.days);
            }
        }
    }

    /// Today as counted up to this moment (the panel asks while open).
    pub fn today_now() -> Day {
        look(false);
        TALLY
            .lock_safe()
            .as_ref()
            .map(|(t, _)| t.today(&today()))
            .unwrap_or_default()
    }

    /// VANTA quits: what was counted since the last time is kept.
    pub fn leave() {
        look(true);
    }

    /// Whether nothing is counted, here or in an earlier run's file.
    pub fn empty() -> bool {
        match TALLY.lock_safe().as_ref() {
            Some((tally, _)) => tally.days.iter().all(|d| d.apps.is_empty()),
            None => super::dir().is_none_or(|d| !d.join(FILE).exists()),
        }
    }

    /// Forgets every day counted, those of an earlier run too.
    pub fn clear() {
        let mut tally = TALLY.lock_safe();
        if let Some((tally, _)) = tally.as_mut() {
            tally.days.clear();
        }
        let Some(dir) = super::dir() else { return };
        match std::fs::remove_file(dir.join(FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                crate::log::error("screen time", &e);
            }
            _ => {}
        }
    }

    /// The window in front, as Windows tells of it.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    mod front {
        use windows::core::PWSTR;
        use windows::Win32::Foundation::{CloseHandle, HWND};
        use windows::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
            PROCESS_QUERY_LIMITED_INFORMATION,
        };
        use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId,
            KillTimer, PostThreadMessageW, SetCoalescableTimer, EVENT_SYSTEM_FOREGROUND, MSG,
            WINEVENT_OUTOFCONTEXT, WM_APP, WM_TIMER,
        };

        /// Told to the watching thread: look every minute from now on
        /// (`wParam` 1), or no more (0).
        const TICK: u32 = WM_APP + 1;
        /// How late Windows may be, to wake the PC for several timers at
        /// once.
        const LATE_MS: u32 = 10_000;
        /// The watching thread (0: not there yet), and whether it is to look
        /// by itself.
        static THREAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        static TICKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

        /// Looks every [`super::LOOK_EVERY`] from now on, or no more.
        pub fn tick(on: bool) {
            use std::sync::atomic::Ordering::SeqCst;
            TICKS.store(on, SeqCst);
            let thread = THREAD.load(SeqCst);
            if thread != 0 {
                // SAFETY: a number posted to a thread of this process.
                let _ = unsafe {
                    PostThreadMessageW(
                        thread,
                        TICK,
                        windows::Win32::Foundation::WPARAM(usize::from(on)),
                        windows::Win32::Foundation::LPARAM(0),
                    )
                };
            }
        }

        /// The thread's timer started or stopped; its number then.
        fn set_timer(timer: usize, on: bool) -> usize {
            // SAFETY: a timer of this thread, with no window or function.
            unsafe {
                if timer != 0 {
                    let _ = KillTimer(None, timer);
                }
                if !on {
                    return 0;
                }
                let every = super::LOOK_EVERY.as_millis() as u32;
                SetCoalescableTimer(None, 0, every, None, LATE_MS)
            }
        }

        static CALL: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

        unsafe extern "system" fn changed(
            _hook: HWINEVENTHOOK,
            _event: u32,
            _hwnd: HWND,
            _object: i32,
            _child: i32,
            _thread: u32,
            _time: u32,
        ) {
            if let Some(f) = CALL.get() {
                f();
            }
        }

        /// Calls `f` on a thread of its own each time another window
        /// comes to the front, for the life of the program.
        pub fn watch(f: impl Fn() + Send + Sync + 'static) {
            if CALL.set(Box::new(f)).is_err() {
                return;
            }
            let _ = std::thread::Builder::new()
                .name("screen-time".into())
                .spawn(|| {
                    // SAFETY: the hook calls a plain function that lives as
                    // long as the program, on this thread, from its message
                    // loop below.
                    unsafe {
                        let hook = SetWinEventHook(
                            EVENT_SYSTEM_FOREGROUND,
                            EVENT_SYSTEM_FOREGROUND,
                            None,
                            Some(changed),
                            0,
                            0,
                            WINEVENT_OUTOFCONTEXT,
                        );
                        if hook.is_invalid() {
                            return;
                        }
                        THREAD.store(
                            windows::Win32::System::Threading::GetCurrentThreadId(),
                            std::sync::atomic::Ordering::SeqCst,
                        );
                        let on = TICKS.load(std::sync::atomic::Ordering::SeqCst);
                        let mut timer = set_timer(0, on);
                        let mut msg = MSG::default();
                        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                            match msg.message {
                                TICK => timer = set_timer(timer, msg.wParam.0 != 0),
                                WM_TIMER => {
                                    if let Some(f) = CALL.get() {
                                        f();
                                    }
                                }
                                _ => {
                                    DispatchMessageW(&msg);
                                }
                            }
                        }
                    }
                });
        }

        /// The program in front's file name, lower case.
        pub fn exe() -> String {
            // SAFETY: plain queries; a handle opened here, read once and
            // closed; the buffer is of the length passed.
            unsafe {
                let mut pid = 0u32;
                GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid));
                let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    return String::new();
                };
                let mut buf = [0u16; 1024];
                let mut len = buf.len() as u32;
                let read = QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                );
                let _ = CloseHandle(process);
                if read.is_err() {
                    return String::new();
                }
                String::from_utf16_lossy(&buf[..len as usize])
                    .rsplit('\\')
                    .next()
                    .unwrap_or_default()
                    .to_lowercase()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The notes are in this file: one word a newer VANTA wrote, or a write
    /// cut short, took them all.
    #[test]
    fn a_file_that_does_not_read_is_kept_and_an_unknown_piece_passed_over() {
        let root = std::env::temp_dir().join(format!("vanta-widgets-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(FILE);
        let kept = root.join("widgets.json.bad");
        let read = || read_from::<Saved>(&path);
        assert!(read().is_none());
        std::fs::write(&path, r#"{"notes":"milk","pieces":["notes","moon"]}"#).unwrap();
        let saved = read().unwrap();
        assert_eq!(
            (saved.notes.as_str(), saved.pieces),
            ("milk", vec![Kind::Notes])
        );
        assert!(!kept.exists());
        std::fs::write(&path, r#"{"notes":"milk","pie"#).unwrap();
        assert!(read().is_none());
        assert!(std::fs::read_to_string(&kept).unwrap().contains("milk"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn pieces_keep_the_panels_order_and_none_twice() {
        let mut s = Saved {
            on: true,
            pieces: Vec::new(),
            ..Saved::default()
        };
        s.put(Kind::Notes, true);
        s.put(Kind::Search, true);
        s.put(Kind::Notes, true);
        assert_eq!(s.pieces, [Kind::Search, Kind::Notes]);
        s.put(Kind::Search, false);
        assert_eq!(s.shown(), [Kind::Notes]);
        assert!(s.has(Kind::Notes) && !s.has(Kind::Search));
        // The panel off: no piece counts as on.
        s.on = false;
        assert!(!s.has(Kind::Notes));
    }

    #[test]
    fn nothing_listens_until_asked() {
        let s = Saved::default();
        // Its key opens it from the first day.
        assert!(s.on);
        assert!(Kind::ALL
            .into_iter()
            .filter(|k| k.listens())
            .all(|k| !s.pieces.contains(&k)));
        for k in Kind::ALL {
            assert!(!k.name().is_empty() && !k.about().is_empty());
        }
    }

    #[test]
    fn a_file_is_brought_within_bounds() {
        let odd: Saved = serde_json::from_str(
            r#"{"on":true,"pieces":["notes","notes","search"],"cities":["Atlantis","Tokyo","Tokyo"],"focus":[0,500,7]}"#,
        )
        .unwrap();
        let s = Saved {
            notes: "ن".repeat(NOTES_MAX),
            ..odd
        }
        .tidy();
        assert_eq!(s.pieces, [Kind::Search, Kind::Notes]);
        assert_eq!(s.cities, ["Tokyo"]);
        assert_eq!(s.focus, [1, 60, 7]);
        assert!(s.notes.len() <= NOTES_MAX && s.notes.chars().all(|c| c == 'ن'));
    }

    /// What the pieces read on this PC, printed: run by hand
    /// (`cargo test -p vanta --lib on_this_pc -- --ignored --nocapture`).
    /// The clipboard's text is replaced by a test word.
    #[cfg(windows)]
    #[test]
    #[ignore = "reads this PC and writes the clipboard"]
    fn on_this_pc() {
        let apps = launcher::from_folders(&launcher::start_menus());
        println!("apps: {}", apps.len());
        for typed in ["note", "calc", "edge"] {
            let found: Vec<&str> = launcher::search(&apps, typed, 3)
                .into_iter()
                .map(|a| a.name.as_str())
                .collect();
            println!("  {typed}: {found:?}");
        }
        for city in ["Makkah", "London", "New York", "Tokyo"] {
            let there = world::find(city).and_then(|c| world::now_in(c.zone));
            println!("{city}: {there:?}");
            assert!(there.is_some());
        }
        println!("desktops: {:?}", desktops::list());
        println!("drives: {:?}", usb::list());
        println!("tray rows: {}", tray_icons::list().len());
        println!("radios: {:?}", radios::read());
        clipboard::listen(true);
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(clipboard::copy_text("vanta clipboard test"));
        std::thread::sleep(std::time::Duration::from_millis(600));
        println!("clipboard: {:?}", clipboard::list());
        assert_eq!(
            clipboard::list().first().map(String::as_str),
            Some("vanta clipboard test")
        );
        clipboard::listen(false);
    }
}
