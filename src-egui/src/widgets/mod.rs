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
            on: false,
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

    pub fn lengths(&self) -> timer::Lengths {
        timer::Lengths {
            work: self.focus[0],
            rest: self.focus[1],
            long_rest: self.focus[2],
        }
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
    crate::windows::aesthetics_page::data_dir()
}

pub(crate) fn read<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    let bytes = std::fs::read(dir()?.join(name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

pub(crate) fn write<T: Serialize>(name: &str, value: &T) {
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(bytes) = serde_json::to_vec_pretty(value) {
        let _ = std::fs::write(dir.join(name), bytes);
    }
}

const FILE: &str = "widgets.json";
static NOW: Mutex<Option<Saved>> = Mutex::new(None);

/// What is chosen now.
pub fn current() -> Saved {
    NOW.lock_safe()
        .get_or_insert_with(|| read::<Saved>(FILE).unwrap_or_default().tidy())
        .clone()
}

/// Saves the choice; the listeners follow at once.
pub fn set(saved: &Saved) {
    let saved = saved.clone().tidy();
    let before = current();
    if before == saved {
        return;
    }
    write(FILE, &saved);
    *NOW.lock_safe() = Some(saved.clone());
    follow(&saved);
    if before.on != saved.on {
        // The panel's shortcut is taken only while the panel is on.
        crate::hotkey::apply(&crate::hotkey::current());
    }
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

/// The panel off and nothing listening ("Reset everything"); notes, the
/// shelf and the chosen cities stay.
pub fn reset() {
    let saved = current();
    if saved.on {
        set(&Saved { on: false, ..saved });
    }
    tray_icons::reset();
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
    /// The count is written to its file this often at most (when a window
    /// changes), and when the panel shows it.
    const SAVE_EVERY: Duration = Duration::from_secs(600);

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
        let exe = crate::hub::front_exe();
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

    /// Counts from now on, or stops and forgets who was in front.
    pub fn screen_time(on: bool) {
        static HOOKED: Once = Once::new();
        if on {
            // The hub can't be asked to stop calling: the call does
            // nothing while this is off.
            HOOKED.call_once(|| crate::hub::on_window_change(|| look(false)));
        }
        let was = ON.swap(on, Ordering::Relaxed);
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
        look(true);
        TALLY
            .lock_safe()
            .as_ref()
            .map(|(t, _)| t.today(&today()))
            .unwrap_or_default()
    }

    /// Before VANTA closes: what was counted is written.
    pub fn close() {
        if ON.load(Ordering::Relaxed) {
            look(true);
        }
    }

    /// Forgets every day counted.
    pub fn clear() {
        if let Some((tally, _)) = TALLY.lock_safe().as_mut() {
            tally.days.clear();
            super::write(FILE, &tally.days);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(!s.on);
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
    /// (`cargo test -p tzt-rig-app --lib on_this_pc -- --ignored --nocapture`).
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

    /// Keeps the tray icon named in `VANTA_TRAY_NAME` out on the taskbar,
    /// or with `VANTA_TRAY_NAME=reset` puts back all VANTA switched: run by
    /// hand to see that Windows follows at once.
    #[cfg(windows)]
    #[test]
    #[ignore = "switches a tray icon on this PC"]
    fn tray_on_this_pc() {
        let name = std::env::var("VANTA_TRAY_NAME").unwrap_or_default();
        if name == "reset" {
            tray_icons::reset();
            return;
        }
        let rows = tray_icons::list();
        let row = rows
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(&name))
            .expect("no such icon");
        println!("{} was shown: {}", row.name, row.shown);
        assert!(tray_icons::show_all(&row.ids, true));
    }
}
