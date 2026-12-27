//! When the video background pauses by itself (`07` P3.4): while the PC
//! is busy, a game is played, Windows is used from another PC or the
//! screens are off. The players see the rest from their own windows (a
//! program in full screen, maximised windows over the video, battery).
//!
//! The load comes from the sensor bus, read only while a player runs and
//! a switch needs it: the processors' share and the graphics card's
//! busiest engine, each less the players' own share, so a video playing
//! does not pause itself. Above the chosen level for 3 s pauses; below it,
//! less 5 %, for 5 s plays again.
//!
//! `#![allow(unsafe_code)]`: Windows' screen-state notification, the
//! Remote Desktop query and the look at the windows over the desktop have
//! no safe wrapper; each call says why it is sound.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use vanta_core::desktop::Pause;

use crate::lock_ext::LockSafe;
use crate::sensors::{self, Game, Gpu, Needs, Reading, Watch};

/// How long the load must stay above the level before the video pauses,
/// and below it, less [`MARGIN`], before it plays again.
const PAUSE_AFTER: Duration = Duration::from_secs(3);
const PLAY_AFTER: Duration = Duration::from_secs(5);
const MARGIN: f64 = 5.0;
/// Each reading is the average over this long before it.
const SAMPLE: Duration = Duration::from_secs(1);

/// Whether the load keeps the video paused: [`Busy::step`] with each
/// reading.
#[derive(Debug, Default)]
pub struct Busy {
    paused: bool,
    /// When the load crossed the line it must stay across.
    since: Option<Instant>,
}

impl Busy {
    /// `load`, %, is the average over the second before `now`; none when
    /// it is unknown, which changes nothing.
    pub fn step(&mut self, load: Option<f64>, above: f64, now: Instant) -> bool {
        let across = match load {
            Some(l) if self.paused => l < above - MARGIN,
            Some(l) => l > above,
            None => false,
        };
        if !across {
            self.since = None;
            return self.paused;
        }
        let since = *self
            .since
            .get_or_insert_with(|| now.checked_sub(SAMPLE).unwrap_or(now));
        let wait = if self.paused { PLAY_AFTER } else { PAUSE_AFTER };
        if now.saturating_duration_since(since) >= wait {
            self.paused = !self.paused;
            self.since = None;
        }
        self.paused
    }

    pub fn paused(&self) -> bool {
        self.paused
    }
}

/// The load of everything but the players, %: the busier of the
/// processors (`cpu`) and the card's busiest engine (`engines`), each less
/// the players' own share; none when neither is known.
pub fn others(
    cpu: Option<f64>,
    engines: &[f64],
    players_cpu: f64,
    players_engines: &[f64],
) -> Option<f64> {
    let cpu = cpu.map(|c| (c - players_cpu).max(0.0));
    let gpu = (!engines.is_empty()).then(|| {
        engines
            .iter()
            .enumerate()
            .map(|(i, e)| (e - players_engines.get(i).copied().unwrap_or(0.0)).max(0.0))
            .fold(0.0, f64::max)
    });
    match (cpu, gpu) {
        (Some(c), Some(g)) => Some(c.max(g)),
        (c, g) => c.or(g),
    }
}

/// A player's running times at a reading: on the processors, and on each
/// engine of the card, 100 ns.
type Times = (Option<u64>, Option<Vec<i64>>, Instant);

/// What the readings' thread shares with the supervisor's.
#[derive(Default)]
struct Shared {
    above: u8,
    players: Vec<u32>,
    before: HashMap<u32, Times>,
    busy: Busy,
    game: bool,
}

impl Shared {
    /// The players' own share since the last reading: of all the
    /// processors, and of each engine of the card, %.
    fn players(&mut self, gpu: Option<&Gpu>, now: Instant) -> (f64, Vec<f64>) {
        let logical = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let mut cpu = 0.0;
        let mut engines = vec![0.0; gpu.map_or(0, |g| g.engines.len())];
        let mut seen = HashMap::new();
        for &pid in &self.players {
            let ran = sensors::cpu_time(pid);
            let drew = gpu.and_then(|g| sensors::engine_times(g.luid, g.engines.len(), pid));
            if let Some((ran_before, drew_before, at)) = self.before.get(&pid) {
                let span = now.saturating_duration_since(*at);
                let ticks = span.as_nanos() as f64 / 100.0;
                if let (Some(a), Some(b)) = (ran_before, ran) {
                    if ticks > 0.0 {
                        cpu += 100.0 * b.saturating_sub(*a) as f64 / (ticks * logical);
                    }
                }
                if let (Some(a), Some(b)) = (drew_before, &drew) {
                    for (sum, share) in engines
                        .iter_mut()
                        .zip(sensors::engine_shares(a, b, span).unwrap_or_default())
                    {
                        *sum += share;
                    }
                }
            }
            seen.insert(pid, (ran, drew, now));
        }
        self.before = seen;
        (cpu, engines)
    }

    /// A reading: whether the load keeps the video paused, and whether a
    /// game is played.
    fn read(&mut self, r: &Reading, now: Instant) -> (bool, bool) {
        let (cpu, engines) = self.players(r.gpu.as_ref(), now);
        let load = others(
            r.cpu,
            r.gpu.as_ref().map_or(&[][..], |g| g.engines.as_slice()),
            cpu,
            &engines,
        );
        let busy = self.busy.step(load, f64::from(self.above), now);
        self.game = matches!(r.game, Game::Playing { .. });
        (busy, self.game)
    }
}

/// Whether the screens are off (`GUID_CONSOLE_DISPLAY_STATE`).
static SCREENS_OFF: AtomicBool = AtomicBool::new(false);
/// Who is told when they turn off or on.
static WAKE: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// Asks the supervisor to look again.
fn wake(to: &Sender<()>) {
    let _ = to.send(());
}

/// What decides, while a player runs (dropped once none does: nothing is
/// read then).
pub struct Pauser {
    shared: Arc<Mutex<Shared>>,
    wake: Sender<()>,
    needs: Needs,
    watch: Option<Watch>,
    screens: Option<win::Screens>,
}

impl Pauser {
    /// `wake` is sent to when a reading changes the answer.
    pub fn new(wake: Sender<()>) -> Self {
        Self {
            shared: Arc::default(),
            wake,
            needs: Needs::default(),
            watch: None,
            screens: None,
        }
    }

    /// Why the players should pause now, for `choice` and the players
    /// `players` (their process ids); none when they should play.
    pub fn reason(&mut self, choice: &Pause, players: &[u32]) -> Option<&'static str> {
        {
            let mut s = self.shared.lock_safe();
            s.above = choice.above();
            s.players = players.to_vec();
        }
        // Read only what the switches need.
        let needs = Needs {
            cpu: choice.busy,
            gpu: choice.busy,
            frames: choice.game,
            ..Needs::default()
        };
        if needs != self.needs {
            self.watch = None;
            *self.shared.lock_safe() = Shared {
                above: choice.above(),
                players: players.to_vec(),
                ..Shared::default()
            };
            if needs != Needs::default() {
                let shared = Arc::clone(&self.shared);
                let to = self.wake.clone();
                self.watch = Some(sensors::watch_with(needs, move |r| {
                    let mut s = shared.lock_safe();
                    let was = (s.busy.paused(), s.game);
                    if s.read(r, Instant::now()) != was {
                        wake(&to);
                    }
                }));
            }
            self.needs = needs;
        }
        if choice.screen_off != self.screens.is_some() {
            self.screens = None;
            if choice.screen_off {
                *WAKE.lock_safe() = Some(self.wake.clone());
                self.screens = win::Screens::watch();
            }
        }
        let s = self.shared.lock_safe();
        if choice.busy && s.busy.paused() {
            Some("the PC is busy")
        } else if choice.game && s.game {
            Some("a game is played")
        } else if choice.remote && win::remote() {
            Some("Windows is used from another PC")
        } else if choice.screen_off && self.screens.is_some() && SCREENS_OFF.load(Ordering::Relaxed)
        {
            Some("the screens are off")
        } else {
            None
        }
    }
}

/// What the players see from their own windows (a program in full screen,
/// battery, maximised windows over them), for wallpapers no player of
/// VANTA's shows: Wallpaper Engine's on the screens `shown` (their
/// rectangles, desktop px).
pub fn without_player(choice: &Pause, shown: &[[i32; 4]]) -> Option<&'static str> {
    if shown.is_empty() {
        return None;
    }
    let battery = choice.battery && win::on_battery();
    let full_screen = choice.full_screen && crate::game_window::foreground_is_fullscreen();
    let covered = choice.covered && covered(shown);
    reason_without_player(battery, full_screen, covered)
}

/// [`without_player`]'s answer from what was read: on battery, a program
/// in full screen, a window over it on every screen.
fn reason_without_player(battery: bool, full_screen: bool, covered: bool) -> Option<&'static str> {
    if battery {
        Some("on battery")
    } else if full_screen {
        Some("a full-screen program is in front")
    } else if covered {
        Some("a maximised window covers it")
    } else {
        None
    }
}

/// A window that hides a whole screen: which (desktop px), and whether it
/// is maximised, else in full screen.
type Over = ([i32; 4], bool);

/// Whether windows hide the wallpaper on every one of the `screens` it is
/// on (desktop px), each screen a window of its own: one picture is decoded
/// for them all, so a screen that still shows it keeps it playing.
pub fn covered(screens: &[[i32; 4]]) -> bool {
    !screens.is_empty() && hidden_by(&win::over_the_desktop(), screens)
}

/// [`covered`]'s answer for the windows `over` the desktop. One of them at
/// least is maximised: programs in full screen alone have a switch of
/// their own.
fn hidden_by(over: &[Over], screens: &[[i32; 4]]) -> bool {
    screens
        .iter()
        .all(|s| over.iter().any(|(screen, _)| screen == s))
        && over
            .iter()
            .any(|(screen, maximised)| *maximised && screens.contains(screen))
}

mod win {
    use std::ffi::c_void;
    use std::sync::atomic::Ordering;

    use windows::core::BOOL;
    use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONULL,
    };
    use windows::Win32::System::Power::{
        PowerSettingRegisterNotification, PowerSettingUnregisterNotification,
        DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS, HPOWERNOTIFY, POWERBROADCAST_SETTING,
    };
    use windows::Win32::System::SystemServices::GUID_CONSOLE_DISPLAY_STATE;
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetSystemMetrics, GetWindowLongW, GetWindowRect, IsIconic,
        IsWindowVisible, IsZoomed, DEVICE_NOTIFY_CALLBACK, GWL_EXSTYLE, PBT_POWERSETTINGCHANGE,
        SM_REMOTESESSION, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };

    use super::{wake, Over, SCREENS_OFF, WAKE};
    use crate::lock_ext::LockSafe;

    /// Whether this session is a Remote Desktop one.
    pub fn remote() -> bool {
        // SAFETY: a plain query.
        unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 }
    }

    /// Whether the PC runs on its battery (not plugged in).
    pub fn on_battery() -> bool {
        use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        let mut status = SYSTEM_POWER_STATUS::default();
        // SAFETY: `status` is a live struct the call fills.
        unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.ACLineStatus == 0
    }

    /// The windows that hide a whole screen, from the front back to the
    /// desktop: Show desktop (Win+D) raises it over them.
    pub fn over_the_desktop() -> Vec<Over> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: `l` is the list passed below, alive for the walk.
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `all`, alive for the call.
        let _ = unsafe { EnumWindows(Some(each), LPARAM((&raw mut all) as isize)) };
        all.into_iter()
            // SAFETY: a plain query; user32 validates the handle.
            .filter(|h| unsafe { IsWindowVisible(*h) }.as_bool())
            .take_while(|h| !is_desktop(*h))
            .filter_map(hides)
            .collect()
    }

    /// Whether `h` is the desktop's own window (its icons and wallpaper).
    fn is_desktop(h: HWND) -> bool {
        let mut class = [0u16; 16];
        // SAFETY: `class` is a writable buffer of the length passed.
        let n = unsafe { GetClassNameW(h, &mut class) };
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        class == "Progman" || class == "WorkerW"
    }

    /// The screen the window `h` hides, if it hides one: maximised, or
    /// over all of it. Windows that let what is under them through (an
    /// overlay) or that Windows keeps out of sight (another desktop's, a
    /// sleeping app's) hide nothing.
    fn hides(h: HWND) -> Option<Over> {
        let through = (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0;
        let mut rect = RECT::default();
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut cloaked = 0u32;
        // SAFETY: plain queries on a window from the system (a stale one
        // fails); `rect`, `info` and `cloaked` are writable and of the
        // sizes passed.
        unsafe {
            let maximised = IsZoomed(h).as_bool();
            if IsIconic(h).as_bool()
                || (!maximised && GetWindowLongW(h, GWL_EXSTYLE) as u32 & through != 0)
                || GetWindowRect(h, &mut rect).is_err()
            {
                return None;
            }
            let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONULL);
            if monitor.is_invalid() || !GetMonitorInfoW(monitor, &mut info).as_bool() {
                return None;
            }
            let m = info.rcMonitor;
            let screen = [m.left, m.top, m.right, m.bottom];
            let whole = [rect.left, rect.top, rect.right, rect.bottom];
            if !maximised && !crate::game_window::covers(whole, screen) {
                return None;
            }
            let _ = DwmGetWindowAttribute(
                h,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                std::mem::size_of::<u32>() as u32,
            );
            (cloaked == 0).then_some((screen, maximised))
        }
    }

    /// Windows' word on the screens: 0 off, 1 on, 2 dimmed (still shown).
    unsafe extern "system" fn changed(_: *const c_void, kind: u32, setting: *const c_void) -> u32 {
        if kind == PBT_POWERSETTINGCHANGE && !setting.is_null() {
            // SAFETY: Windows passes a `POWERBROADCAST_SETTING` with this
            // kind, its data a DWORD whose first byte is the state.
            let s = unsafe { &*setting.cast::<POWERBROADCAST_SETTING>() };
            if s.PowerSetting == GUID_CONSOLE_DISPLAY_STATE && s.DataLength >= 1 {
                SCREENS_OFF.store(s.Data[0] == 0, Ordering::Relaxed);
                if let Some(to) = WAKE.lock_safe().as_ref() {
                    wake(to);
                }
            }
        }
        0
    }

    /// Told when the screens turn off or on, until dropped. Windows says
    /// how they are as soon as this starts.
    pub struct Screens {
        handle: *mut c_void,
        _params: Box<DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS>,
    }

    impl Screens {
        pub fn watch() -> Option<Self> {
            SCREENS_OFF.store(false, Ordering::Relaxed);
            let params = Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
                Callback: Some(changed),
                Context: std::ptr::null_mut(),
            });
            let mut handle = std::ptr::null_mut();
            // SAFETY: the parameters live in the box as long as the
            // registration (dropped after it is ended).
            let done = unsafe {
                PowerSettingRegisterNotification(
                    &GUID_CONSOLE_DISPLAY_STATE,
                    DEVICE_NOTIFY_CALLBACK,
                    HANDLE((&raw const *params).cast_mut().cast()),
                    &mut handle,
                )
            };
            (done == ERROR_SUCCESS).then_some(Self {
                handle,
                _params: params,
            })
        }
    }

    impl Drop for Screens {
        fn drop(&mut self) {
            // SAFETY: the registration made in `watch`.
            let _ =
                unsafe { PowerSettingUnregisterNotification(HPOWERNOTIFY(self.handle as isize)) };
            SCREENS_OFF.store(false, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_without_a_player_pauses_for_what_a_player_would_see() {
        assert_eq!(reason_without_player(false, false, false), None);
        assert_eq!(
            reason_without_player(true, false, false),
            Some("on battery")
        );
        assert_eq!(
            reason_without_player(false, true, false),
            Some("a full-screen program is in front")
        );
        assert_eq!(
            reason_without_player(false, false, true),
            Some("a maximised window covers it")
        );
        // Nothing shown: nothing to pause.
        assert_eq!(without_player(&Pause::default(), &[]), None);
        assert!(!covered(&[]));
    }

    #[test]
    fn a_wallpaper_on_several_screens_is_covered_once_each_has_a_window_over_it() {
        let one = [0, 0, 1920, 1080];
        let two = [1920, 0, 3840, 1080];
        let (maximised, full_screen) = (true, false);
        // On one screen, that screen's window; another screen's is nothing.
        assert!(hidden_by(&[(one, maximised)], &[one]));
        assert!(!hidden_by(&[(two, maximised)], &[one]));
        assert!(!hidden_by(&[], &[one]));
        // On both: a window on one leaves the other showing it.
        assert!(!hidden_by(&[(one, maximised)], &[one, two]));
        assert!(hidden_by(
            &[(two, maximised), (one, maximised)],
            &[one, two]
        ));
        // A program in full screen hides its screen too, but alone it is
        // the full-screen switch's.
        assert!(hidden_by(
            &[(two, full_screen), (one, maximised)],
            &[one, two]
        ));
        assert!(!hidden_by(&[(one, full_screen)], &[one]));
        assert!(!hidden_by(&[(one, full_screen), (two, maximised)], &[one]));
    }

    /// `step` once a second from `t`, with each load; the answers.
    fn run(busy: &mut Busy, t: &mut Instant, loads: &[f64], above: f64) -> Vec<bool> {
        loads
            .iter()
            .map(|l| {
                *t += SAMPLE;
                busy.step(Some(*l), above, *t)
            })
            .collect()
    }

    #[test]
    fn pauses_after_three_seconds_above_and_plays_after_five_below() {
        let mut b = Busy::default();
        let mut t = Instant::now();
        // Two seconds above, then a dip: nothing.
        assert_eq!(
            run(&mut b, &mut t, &[50.0, 50.0, 30.0], 40.0),
            [false, false, false]
        );
        // The third second above pauses.
        assert_eq!(
            run(&mut b, &mut t, &[41.0, 45.0, 90.0], 40.0),
            [false, false, true]
        );
        // Under the level but not 5 % under: still paused.
        assert_eq!(
            run(&mut b, &mut t, &[36.0, 36.0, 36.0, 36.0, 36.0, 36.0], 40.0),
            [true; 6]
        );
        // Four seconds 5 % under, then up again: still paused.
        assert_eq!(
            run(&mut b, &mut t, &[20.0, 20.0, 20.0, 20.0, 60.0], 40.0),
            [true; 5]
        );
        // The fifth second 5 % under plays.
        assert_eq!(
            run(&mut b, &mut t, &[34.0, 20.0, 20.0, 20.0, 20.0], 40.0),
            [true, true, true, true, false]
        );
        assert!(!b.paused());
    }

    #[test]
    fn an_unknown_load_changes_nothing() {
        let mut b = Busy::default();
        let mut t = Instant::now();
        run(&mut b, &mut t, &[80.0, 80.0], 40.0);
        t += SAMPLE;
        assert!(!b.step(None, 40.0, t));
        // The count starts again.
        assert_eq!(
            run(&mut b, &mut t, &[80.0, 80.0, 80.0], 40.0),
            [false, false, true]
        );
        t += SAMPLE;
        assert!(b.step(None, 40.0, t));
    }

    #[test]
    fn the_players_own_share_is_left_out() {
        // The processors at 30 %, the video at 25 % of them: 5 %. The
        // card's busiest engine is the video's (60 % of 70 %): the other
        // engine, at 20 %, is the load.
        assert_eq!(
            others(Some(30.0), &[70.0, 20.0], 25.0, &[60.0, 0.0]),
            Some(20.0)
        );
        // Never below nothing.
        assert_eq!(others(Some(10.0), &[5.0], 25.0, &[9.0]), Some(0.0));
        // One known alone, or neither.
        assert_eq!(others(None, &[50.0], 0.0, &[]), Some(50.0));
        assert_eq!(others(Some(45.0), &[], 0.0, &[]), Some(45.0));
        assert_eq!(others(None, &[], 0.0, &[]), None);
    }

    #[test]
    fn a_players_times_can_be_read() {
        // This process stands for a player.
        let me = std::process::id();
        assert!(sensors::cpu_time(me).is_some());
        let mut s = Shared {
            players: vec![me],
            ..Shared::default()
        };
        let t = Instant::now();
        assert_eq!(s.players(None, t), (0.0, Vec::new()));
        // Busy for a while: its share shows on the next reading.
        let until = Instant::now() + Duration::from_millis(300);
        let mut n = 0u64;
        while Instant::now() < until {
            n = n.wrapping_add(1);
        }
        std::hint::black_box(n);
        let (cpu, _) = s.players(None, Instant::now());
        assert!(cpu > 0.0, "{cpu}");
    }
}
