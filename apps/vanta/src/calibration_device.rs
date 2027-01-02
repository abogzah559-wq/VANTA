//! The screens the guided calibration sets (`07` P4) and the calls that
//! reach them: what each screen lets the PC set, the values put on it live,
//! kept at the end or undone, and read back to show the screen took them.
//!
//! The screen's own brightness, contrast and sharpness go over DDC/CI, a
//! built-in screen's brightness through Windows (WMI), the colour curve
//! to the graphics card at once and into a colour profile when kept, HDR
//! values into an HDR profile. DDC/CI and WMI calls take a moment each: a
//! worker thread puts on the latest value of each and drops the ones a
//! moving slider left behind.
//!
//! What a screen or the graphics card refuses is kept ([`refused`]) for the
//! page and the wizard to say.
//!
//! Tests give a fake set of screens ([`use_fake`]): nothing real is
//! called, what would have been is logged, and what the screens report is
//! what was put on them (none of it, for a screen that takes nothing).

use crate::calibration::{changes, check_level, same_ramp, Can, Checked, Control, Values};
use crate::display_control::{self as dc, ColorAdjust, Hdr};
use crate::hdr_cal::Light;
use crate::lock_ext::LockSafe;
use crate::screen_results::{Outcome, Setting};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Mutex, OnceLock};

/// One screen, as the calibration finds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    /// Its device ID (`MONITOR\…`): what its profile and outcome go by.
    pub id: String,
    /// Its GDI name (`\\.\DISPLAY1`): what its curve goes to.
    pub device: String,
    /// Windows' number for it.
    pub number: u32,
    pub name: String,
    pub built_in: bool,
    pub primary: bool,
    /// Left, top, right, bottom in desktop pixels.
    pub rect: [i32; 4],
    pub hmonitor: isize,
    pub hdr: Option<Hdr>,
    /// Windows' brightness instance of a built-in screen.
    pub panel: Option<String>,
    pub can: Can,
}

/// A fake set of screens for tests.
#[derive(Debug, Clone, Default)]
pub struct Fake {
    pub screens: Vec<Screen>,
    /// What was put on or kept, in order: `brightness 62`, `curve 1.10 +0
    /// 0`, `keep VANTA-….icm`, `forget`…
    pub log: Vec<String>,
    /// What each screen reports, by its ID: brightness, contrast,
    /// sharpness, Windows' brightness.
    pub levels: BTreeMap<String, [Option<u32>; 4]>,
    pub ramps: BTreeMap<String, [[u16; 256]; 3]>,
    pub profiles: BTreeMap<String, String>,
    /// What each screen's HDR profile says.
    pub lights: BTreeMap<String, Light>,
    /// What Windows goes by for each screen ([`dc::uses`]).
    pub uses: BTreeMap<String, (Option<bool>, Option<bool>)>,
    /// The screens take nothing: what is read back stays as it was.
    pub deaf: bool,
    /// The screens and the graphics card say no to every value.
    pub refuses: bool,
}

impl Fake {
    pub fn new(screens: Vec<Screen>) -> Self {
        let levels = screens
            .iter()
            .map(|s| {
                let now = |v: Option<(u32, u32, u32)>| v.map(|v| v.1);
                (
                    s.id.clone(),
                    [
                        now(s.can.brightness),
                        now(s.can.contrast),
                        now(s.can.sharpness),
                        s.can.panel,
                    ],
                )
            })
            .collect();
        Self {
            screens,
            levels,
            ..Self::default()
        }
    }

    /// Its screens as a new read finds them: at the levels they have now.
    fn read(&self) -> Vec<Screen> {
        let mut screens = self.screens.clone();
        for s in &mut screens {
            let Some(now) = self.levels.get(&s.id) else {
                continue;
            };
            let can = &mut s.can;
            for (level, now) in [&mut can.brightness, &mut can.contrast, &mut can.sharpness]
                .into_iter()
                .zip(now)
            {
                if let (Some(level), Some(now)) = (level, now) {
                    level.1 = *now;
                }
            }
            can.panel = can.panel.and(now[3]);
        }
        screens
    }
}

static FAKE: Mutex<Option<Fake>> = Mutex::new(None);

/// Uses `fake` instead of the real screens (tests); none: the real ones.
pub fn use_fake(fake: Option<Fake>) {
    REFUSED.lock_safe().clear();
    *FAKE.lock_safe() = fake;
}

/// `f` on the fake screens, when tests gave them.
pub fn with_fake<T>(f: impl FnOnce(&mut Fake) -> T) -> Option<T> {
    FAKE.lock_safe().as_mut().map(f)
}

/// Every screen with what it lets the PC set. Asking each over DDC/CI
/// takes a moment: call it off the UI thread.
pub fn screens() -> Vec<Screen> {
    if let Some(list) = with_fake(|f| f.read()) {
        return list;
    }
    let panels = vanta_core::panel_brightness::levels();
    dc::monitors()
        .into_iter()
        .map(|m| {
            let panel = if m.brightness.is_none() {
                panels
                    .iter()
                    .find(|(i, _)| vanta_core::panel_brightness::same_screen(i, &m.monitor_id))
            } else {
                None
            };
            let sharpness = m.brightness.and_then(|_| dc::sharpness(m.hmonitor));
            Screen {
                can: Can {
                    brightness: m.brightness,
                    contrast: m.contrast,
                    sharpness,
                    panel: panel.map(|p| u32::from(p.1)),
                    hdr: m.hdr.is_some_and(|h| h.on),
                },
                panel: panel.map(|p| p.0.clone()),
                id: m.monitor_id,
                device: m.device,
                number: m.number,
                name: m.name,
                built_in: m.built_in,
                primary: m.primary,
                rect: m.rect,
                hmonitor: m.hmonitor,
                hdr: m.hdr,
            }
        })
        .collect()
}

/// `screen` as Windows has it now, by its ID: screens that come, go or turn
/// to HDR give it another place, name on the graphics card or handle.
/// None: it is gone. Does not ask the screen itself.
pub fn now(screen: &Screen) -> Option<Screen> {
    let fake = with_fake(|f| f.screens.iter().find(|s| s.id == screen.id).cloned());
    if let Some(found) = fake {
        return found.map(|s| Screen {
            can: Can {
                hdr: s.can.hdr,
                ..screen.can
            },
            ..s
        });
    }
    let m = dc::places()
        .into_iter()
        .find(|m| m.monitor_id == screen.id)?;
    Some(Screen {
        device: m.device,
        number: m.number,
        primary: m.primary,
        rect: m.rect,
        hmonitor: m.hmonitor,
        hdr: m.hdr,
        can: Can {
            hdr: m.hdr.is_some_and(|h| h.on),
            ..screen.can
        },
        ..screen.clone()
    })
}

/// What was not taken on each screen, by its ID (the curve as
/// [`Control::Gamma`], whichever of its three was moved).
static REFUSED: Mutex<BTreeMap<String, Vec<Control>>> = Mutex::new(BTreeMap::new());

/// Told when [`refused`] changes, on any thread.
type Hook = Box<dyn Fn() + Send>;
static ON_REFUSED: Mutex<Option<Hook>> = Mutex::new(None);

pub fn on_refused(f: impl Fn() + Send + 'static) {
    *ON_REFUSED.lock_safe() = Some(Box::new(f));
}

/// The values last put on `screen` that it, or the graphics card, did not
/// take.
pub fn refused(screen: &Screen) -> Vec<Control> {
    let all = REFUSED.lock_safe();
    all.get(&screen.id).cloned().unwrap_or_default()
}

/// What the screen `id` did not take is of before: its values are put on
/// again.
fn clear(id: &str) {
    let had = REFUSED.lock_safe().remove(id);
    if had.is_some_and(|list| !list.is_empty()) {
        tell();
    }
}

/// [`refused`] changed.
fn tell() {
    if let Some(f) = ON_REFUSED.lock_safe().as_ref() {
        f();
    }
}

/// Notes whether `control`'s value was taken on the screen `id`.
fn note(id: &str, control: Control, took: bool) {
    let was = {
        let mut all = REFUSED.lock_safe();
        let list = all.entry(id.to_owned()).or_default();
        let was = list.contains(&control);
        if took {
            list.retain(|c| *c != control);
        } else if !was {
            list.push(control);
        }
        was
    };
    if was == took {
        tell();
    }
}

fn colours_file() -> Option<std::path::PathBuf> {
    // 0.1.0's file: the curves it put on stay VANTA's.
    vanta_core::paths::data_dir().map(|d| d.join("screen-colours.json"))
}

/// The colour curve VANTA keeps on each screen, by its ID.
pub fn colours() -> BTreeMap<String, ColorAdjust> {
    colours_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_colour(id: &str, colour: ColorAdjust) {
    let mut all = colours();
    if colour.is_neutral() {
        all.remove(id);
    } else {
        all.insert(id.to_owned(), colour);
    }
    if let Some(f) = colours_file() {
        if let Some(d) = f.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text = serde_json::to_string_pretty(&all).unwrap_or_default();
        crate::log::failed("display", vanta_core::settings::write_whole(f, text));
    }
}

/// The values on `screen` now: its curve as VANTA keeps it and the levels
/// it reported; in HDR what the last calibration left on, which Windows
/// doesn't tell.
pub fn values(screen: &Screen) -> Values {
    let colour = colours().get(&screen.id).copied().unwrap_or_default();
    let mut v = Values::of(&screen.can, colour);
    if screen.can.hdr {
        let kept = crate::screen_results::load();
        set_hdr(&mut v, kept.get(&screen.id).and_then(|o| o.on().0.hdr));
    }
    v
}

/// `v` with the HDR values an outcome keeps, when it has them.
fn set_hdr(v: &mut Values, hdr: Option<[f32; 4]>) {
    if let Some([black, peak, full, saturation]) = hdr {
        (v.hdr_black, v.hdr_peak, v.hdr_full, v.hdr_saturation) = (black, peak, full, saturation);
    }
}

/// A level for the worker: which screen, what, the value.
enum Level {
    Brightness(isize),
    Contrast(isize),
    Sharpness(isize),
    Panel(String),
}

impl Level {
    fn key(&self) -> (u8, String) {
        match self {
            Self::Brightness(h) => (0, h.to_string()),
            Self::Contrast(h) => (1, h.to_string()),
            Self::Sharpness(h) => (2, h.to_string()),
            Self::Panel(i) => (3, i.clone()),
        }
    }

    fn control(&self) -> Control {
        match self {
            Self::Brightness(_) => Control::Brightness,
            Self::Contrast(_) => Control::Contrast,
            Self::Sharpness(_) => Control::Sharpness,
            Self::Panel(_) => Control::Panel,
        }
    }

    /// Puts it on; whether it was taken.
    fn put(&self, v: u32) -> bool {
        match self {
            Self::Brightness(h) => dc::set_brightness(*h, v),
            Self::Contrast(h) => dc::set_contrast(*h, v),
            Self::Sharpness(h) => dc::set_sharpness(*h, v),
            Self::Panel(i) => vanta_core::panel_brightness::set(i, v.min(100) as u8),
        }
    }
}

/// What the worker is given.
enum Job {
    /// A level's value, for the screen with this ID.
    Put(Level, u32, String),
    /// Say so once everything before this is on.
    Tell(Sender<()>),
}

static WORKER: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();

/// Waits until the levels handed over are on, no longer than `limit`
/// (VANTA ends: its threads with it).
pub fn settle(limit: std::time::Duration) {
    let Some(worker) = WORKER.get() else {
        return;
    };
    let (tell, told) = channel();
    let sent = worker.lock_safe().send(Job::Tell(tell));
    if sent.is_ok() {
        let _ = told.recv_timeout(limit);
    }
}

/// Hands a level of the screen `id` to the worker, which puts on the latest
/// of each.
fn send(level: Level, v: u32, id: &str) {
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let _ = std::thread::Builder::new()
            .name("calibration".into())
            .spawn(move || {
                while let Ok(first) = rx.recv() {
                    let (latest, tell) = gathered(first, || rx.try_recv().ok());
                    for (level, v, id) in latest {
                        note(&id, level.control(), level.put(v));
                    }
                    for t in tell {
                        let _ = t.send(());
                    }
                }
            });
        Mutex::new(tx)
    });
    let _ = tx.lock_safe().send(Job::Put(level, v, id.to_owned()));
}

/// A level, its value and the ID of its screen.
type Wanted = (Level, u32, String);

/// `first` and all that waits behind it (`next`): the latest of each level,
/// and who is to be told once they are on.
fn gathered(first: Job, mut next: impl FnMut() -> Option<Job>) -> (Vec<Wanted>, Vec<Sender<()>>) {
    let (mut latest, mut tell) = (Vec::<Wanted>::new(), Vec::new());
    let mut job = Some(first);
    while let Some(now) = job {
        match now {
            Job::Put(level, v, id) => {
                latest.retain(|(l, ..)| l.key() != level.key());
                latest.push((level, v, id));
            }
            Job::Tell(t) => tell.push(t),
        }
        job = next();
    }
    (latest, tell)
}

/// What a screen had of colour before VANTA: the PC maker's profile, or one
/// made with a colorimeter. Given back when VANTA's goes.
#[derive(Debug, Clone, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Own {
    /// The curve on the graphics card, its three colours one after another
    /// (empty: it could not be read).
    curve: Vec<u16>,
    /// As [`dc::uses`] says.
    per_user: Option<bool>,
    managed: Option<bool>,
}

impl Own {
    fn ramp(&self) -> Option<[[u16; 256]; 3]> {
        match self.curve.as_chunks::<256>() {
            ([red, green, blue], []) => Some([*red, *green, *blue]),
            _ => None,
        }
    }
}

/// As the screens were when their calibration began, by their ID.
static OWN: Mutex<BTreeMap<String, Own>> = Mutex::new(BTreeMap::new());

fn own_file() -> Option<std::path::PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join("screen-own.json"))
}

/// [`Own`] of the screens VANTA keeps a curve on.
fn owns() -> BTreeMap<String, Own> {
    own_file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_owns(all: &BTreeMap<String, Own>) {
    let Some(f) = own_file() else { return };
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let text = serde_json::to_string(all).unwrap_or_default();
    if let Err(e) = vanta_core::settings::write_whole(f, text) {
        crate::log::error("a screen's own colours", &e);
    }
}

/// A calibration of `screen` begins: the curve it has is read, when it is
/// not VANTA's.
pub fn begin(screen: &Screen) {
    clear(&screen.id);
    if colours().contains_key(&screen.id) || owns().contains_key(&screen.id) {
        return;
    }
    let curve = match with_fake(|f| f.ramps.get(&screen.id).copied()) {
        Some(ramp) => ramp,
        None => dc::read_ramp(&screen.device),
    };
    let own = Own {
        curve: curve.map(|r| r.concat()).unwrap_or_default(),
        ..Own::default()
    };
    OWN.lock_safe().insert(screen.id.clone(), own);
}

/// The curve `colour` puts on `screen`: the screen's own when it is plain.
fn curve_of(screen: &Screen, colour: &ColorAdjust) -> [[u16; 256]; 3] {
    if colour.is_neutral() {
        let kept = owns().get(&screen.id).and_then(Own::ramp);
        let begun = || OWN.lock_safe().get(&screen.id).and_then(Own::ramp);
        if let Some(own) = kept.or_else(begun) {
            return own;
        }
    }
    colour.ramp()
}

fn put_curve(screen: &Screen, ramp: &[[u16; 256]; 3]) {
    let fake = with_fake(|f| {
        if !f.deaf && !f.refuses {
            f.ramps.insert(screen.id.clone(), *ramp);
        }
        !f.refuses
    });
    let took = fake.unwrap_or_else(|| dc::apply_ramp(&screen.device, ramp));
    note(&screen.id, Control::Gamma, took);
}

/// Keeps `colour` for `screen` in a colour profile; a plain one takes
/// VANTA's off, and the screen goes by what it had before.
fn keep_colour(screen: &Screen, colour: &ColorAdjust) -> Result<(), String> {
    let first = !colours().contains_key(&screen.id);
    save_colour(&screen.id, *colour);
    let mut all = owns();
    if first && !colour.is_neutral() && !all.contains_key(&screen.id) {
        let begun = OWN.lock_safe().get(&screen.id).cloned();
        let uses = with_fake(|f| f.uses.get(&screen.id).copied().unwrap_or_default());
        let (per_user, managed) = uses.unwrap_or_else(|| dc::uses(&screen.id));
        let own = Own {
            per_user,
            managed,
            ..begun.unwrap_or_default()
        };
        all.insert(screen.id.clone(), own);
        save_owns(&all);
    }
    if with_fake(|_| ()).is_none() {
        dc::keep(&screen.id, colour)?;
    }
    if !colour.is_neutral() {
        return Ok(());
    }
    let Some(own) = all.remove(&screen.id) else {
        return Ok(());
    };
    // One switch for the whole PC: the last screen gives it back.
    let managed = match all.values_mut().next() {
        Some(other) => {
            if own.managed == Some(false) {
                other.managed = own.managed;
            }
            None
        }
        None => own.managed,
    };
    let given = with_fake(|f| {
        let uses = f.uses.entry(screen.id.clone()).or_default();
        uses.0 = own.per_user.or(uses.0);
        uses.1 = managed.or(uses.1);
    });
    if given.is_none() {
        dc::use_again(&screen.id, own.per_user, managed);
    }
    if let Some(ramp) = own.ramp() {
        put_curve(screen, &ramp);
    }
    save_owns(&all);
    Ok(())
}

/// The curve as the log writes it.
fn curve_text(c: &ColorAdjust) -> String {
    format!(
        "curve {:.2} {:+.0} {:+.0}",
        c.gamma,
        c.black * 100.0,
        (c.red - c.blue) / 0.3 * 100.0
    )
}

/// Puts `control`'s value in `v` on `screen` now.
pub fn put(screen: &Screen, control: Control, v: &Values) {
    let level = |x: Option<u32>| x.unwrap_or(0);
    let (what, value) = match control {
        Control::Brightness => (Level::Brightness(screen.hmonitor), level(v.brightness)),
        Control::Contrast => (Level::Contrast(screen.hmonitor), level(v.contrast)),
        Control::Sharpness => (Level::Sharpness(screen.hmonitor), level(v.sharpness)),
        Control::Panel => match &screen.panel {
            Some(i) => (Level::Panel(i.clone()), level(v.panel)),
            None => return,
        },
        Control::Black | Control::Gamma | Control::Warmth => {
            with_fake(|f| f.log.push(curve_text(&v.colour)));
            put_curve(screen, &curve_of(screen, &v.colour));
            return;
        }
        // The HDR picture shows these; they reach Windows when kept.
        Control::HdrBlack | Control::HdrPeak | Control::HdrFull | Control::HdrSaturation => return,
    };
    let slot = match what {
        Level::Brightness(_) => 0,
        Level::Contrast(_) => 1,
        Level::Sharpness(_) => 2,
        Level::Panel(_) => 3,
    };
    let fake = with_fake(|f| {
        let name = ["brightness", "contrast", "sharpness", "panel"][slot];
        f.log.push(format!("{name} {value}"));
        if !f.deaf && !f.refuses {
            f.levels.entry(screen.id.clone()).or_default()[slot] = Some(value);
        }
        !f.refuses
    });
    match fake {
        Some(took) => note(&screen.id, what.control(), took),
        None => send(what, value, &screen.id),
    }
}

/// Every value of `to` that differs from `from` put on `screen`: Before
/// and After, and undo.
pub fn put_all(screen: &Screen, from: &Values, to: &Values) {
    clear(&screen.id);
    for control in [
        Control::Brightness,
        Control::Contrast,
        Control::Sharpness,
        Control::Panel,
    ] {
        if from.get(control) != to.get(control) {
            put(screen, control, to);
        }
    }
    if from.colour != to.colour {
        put(screen, Control::Gamma, to);
    }
}

/// The settings `v` as an outcome keeps them.
pub fn setting(screen: &Screen, v: &Values) -> Setting {
    Setting {
        colour: v.colour,
        brightness: v.brightness,
        contrast: v.contrast,
        sharpness: v.sharpness,
        panel: v.panel,
        hdr: screen
            .can
            .hdr
            .then_some([v.hdr_black, v.hdr_peak, v.hdr_full, v.hdr_saturation]),
    }
}

/// Keeps the calibration of `screen`: the curve in a colour profile (none
/// when it is plain) or the HDR values in an HDR profile, and the outcome
/// for the Display page; `last` is the outcome it had as the calibration
/// began. The screen's own levels are in the screen already. Returns the
/// profile's file name, empty when there is none.
pub fn keep(
    screen: &Screen,
    start: &Values,
    now: &Values,
    last: Option<&Outcome>,
) -> Result<String, String> {
    let had = if screen.can.hdr {
        hdr_profile(last)
    } else {
        String::new()
    };
    let profile = if screen.can.hdr {
        keep_hdr(screen, start, now, last, &had)?
    } else {
        let name = if now.colour.is_neutral() {
            String::new()
        } else {
            dc::profile_name(&screen.id)
        };
        with_fake(|f| {
            f.log.push(format!("keep {name}"));
            if !f.deaf && !name.is_empty() {
                f.profiles.insert(screen.id.clone(), name.clone());
            }
        });
        keep_colour(screen, &now.colour)?;
        name
    };
    let mut all = crate::screen_results::load();
    all.insert(
        screen.id.clone(),
        Outcome {
            name: screen.name.clone(),
            date: crate::screen_results::today(),
            before: setting(screen, start),
            after: setting(screen, now),
            profile: profile.clone(),
            before_profile: had,
            before_on: false,
        },
    );
    crate::screen_results::save(&all);
    Ok(profile)
}

/// What an HDR profile holds.
const HDR: [Control; 4] = [
    Control::HdrBlack,
    Control::HdrPeak,
    Control::HdrFull,
    Control::HdrSaturation,
];

/// The HDR profile that `outcome` left on (empty: none).
fn hdr_profile(outcome: Option<&Outcome>) -> String {
    outcome
        .map(Outcome::on)
        .filter(|(setting, _)| setting.hdr.is_some())
        .map(|(_, profile)| profile.to_owned())
        .unwrap_or_default()
}

/// Keeps `now`'s HDR values in the screen's profile. When none moved it
/// goes by the one it `had` (empty: none): put back only when the outcome
/// is not the `last` one any more, which is when this calibration was kept
/// once already.
fn keep_hdr(
    screen: &Screen,
    start: &Values,
    now: &Values,
    last: Option<&Outcome>,
    had: &str,
) -> Result<String, String> {
    if !changes(start, now, &HDR).is_empty() {
        put_hdr(screen, now, true)?;
        return Ok(crate::hdr_cal::profile_file(&screen.id));
    }
    if crate::screen_results::load().get(&screen.id) != last {
        put_hdr(screen, start, !had.is_empty())?;
    }
    Ok(had.to_owned())
}

/// Makes `v`'s HDR values the profile Windows uses for `screen`, or takes
/// VANTA's off it (not `on`).
fn put_hdr(screen: &Screen, v: &Values, on: bool) -> Result<(), String> {
    let light = Light {
        black: f64::from(v.hdr_black),
        peak: f64::from(v.hdr_peak),
        full: f64::from(v.hdr_full),
        saturation: f64::from(v.hdr_saturation),
    };
    let fake = with_fake(|f| {
        if !on {
            f.log.push("forget".to_owned());
            f.profiles.remove(&screen.id);
            f.lights.remove(&screen.id);
            return;
        }
        let name = crate::hdr_cal::profile_file(&screen.id);
        f.log.push(format!("keep {name}"));
        if !f.deaf {
            f.profiles.insert(screen.id.clone(), name);
            f.lights.insert(screen.id.clone(), light);
        }
    });
    if fake.is_some() {
        return Ok(());
    }
    let hdr = screen.hdr.ok_or("this screen has no HDR")?;
    if on {
        return crate::hdr_cal::keep(&hdr, &screen.id, &light);
    }
    crate::hdr_cal::forget(&hdr, &screen.id);
    Ok(())
}

/// Takes `screen` back to `start`, as it was before a calibration that was
/// kept: to the one it had `before`, with its profile and outcome, or to
/// none ([`undo`]).
pub fn go_back(screen: &Screen, now: &Values, start: &Values, before: Option<Outcome>) {
    let Some(before) = before else {
        undo(screen, now, start);
        return;
    };
    put_all(screen, now, start);
    if let Err(e) = keep(screen, start, start, Some(&before)) {
        crate::log::error("a calibration undone", &e);
    }
    let mut all = crate::screen_results::load();
    all.insert(screen.id.clone(), before);
    crate::screen_results::save(&all);
}

/// Undoes the calibration of `screen`: `start`'s values back on, VANTA's
/// profile off and its outcome gone.
pub fn undo(screen: &Screen, now: &Values, start: &Values) {
    put_all(screen, now, start);
    let off = if screen.can.hdr {
        put_hdr(screen, start, false)
    } else {
        with_fake(|f| {
            f.log.push("forget".to_owned());
            f.profiles.remove(&screen.id);
        });
        // A plain curve takes the profile off; another is kept.
        keep_colour(screen, &start.colour)
    };
    if let Err(e) = off {
        crate::log::error("a calibration undone", &e);
    }
    let mut all = crate::screen_results::load();
    if all.remove(&screen.id).is_some() {
        crate::screen_results::save(&all);
    }
}

/// `setting`'s values on a screen that `can` this.
pub fn values_of(can: &Can, setting: &Setting) -> Values {
    let mut v = Values::of(can, setting.colour);
    v.brightness = setting.brightness.or(v.brightness);
    v.contrast = setting.contrast.or(v.contrast);
    v.sharpness = setting.sharpness.or(v.sharpness);
    v.panel = setting.panel.or(v.panel);
    set_hdr(&mut v, setting.hdr);
    v
}

/// Puts the last calibration's After (`after`) or Before on `screen` and
/// keeps it, as the Display page's Before and After do.
pub fn show_outcome(screen: &Screen, outcome: &Outcome, after: bool) {
    begin(screen);
    let (from, to) = if after {
        (&outcome.before, &outcome.after)
    } else {
        (&outcome.after, &outcome.before)
    };
    let (from, to) = (values_of(&screen.can, from), values_of(&screen.can, to));
    put_all(screen, &from, &to);
    with_fake(|f| {
        f.log
            .push(format!("show {}", if after { "after" } else { "before" }));
        if after && !outcome.profile.is_empty() {
            f.profiles
                .insert(screen.id.clone(), outcome.profile.clone());
        } else {
            f.profiles.remove(&screen.id);
        }
    });
    let shown = if screen.can.hdr {
        let profile = if after {
            &outcome.profile
        } else {
            &outcome.before_profile
        };
        put_hdr(screen, &to, !profile.is_empty())
    } else {
        keep_colour(screen, &to.colour)
    };
    if let Err(e) = shown {
        crate::log::error("a screen's colours", &e);
        return;
    }
    let mut all = crate::screen_results::load();
    if let Some(o) = all.get_mut(&screen.id) {
        o.before_on = !after;
        crate::screen_results::save(&all);
    }
}

/// Whether a calibration kept under the name `kept` was made on another
/// screen than the one named `now`. One that gave no name (then it is called
/// by its output, "DISPLAY1") may be the same: it is left.
fn of_another(kept: &str, now: &str) -> bool {
    let named = |name: &str| {
        !name.is_empty()
            && name
                .strip_prefix("DISPLAY")
                .is_none_or(|n| n.bytes().any(|b| !b.is_ascii_digit()))
    };
    named(kept) && named(now) && kept != now
}

/// Takes back the calibrations kept under an ID that is another screen's of
/// `screens`, as VANTA kept them while it went by the first screen an output
/// ever showed: that one would go by colours that are not its own.
pub fn take_back_strays(screens: &[Screen]) {
    for (id, o) in crate::screen_results::load() {
        let Some(screen) = screens.iter().find(|s| s.id == id) else {
            continue;
        };
        if !of_another(&o.name, &screen.name) {
            continue;
        }
        let now = values(screen);
        if o.after.hdr.is_some() {
            // An HDR profile went to the screen itself, whatever the ID.
            let its = screens.iter().find(|s| s.name == o.name);
            let there = Screen {
                hdr: its.and_then(|s| s.hdr).or(screen.hdr),
                ..screen.clone()
            };
            if let Err(e) = put_hdr(&there, &now, false) {
                crate::log::error("another screen's HDR profile", &e);
            }
        }
        // The curve read as it began was the other screen's too.
        let mut all = owns();
        if let Some(own) = all.get_mut(&id) {
            own.curve.clear();
            save_owns(&all);
        }
        let screen = Screen {
            can: Can {
                hdr: false,
                ..screen.can
            },
            ..screen.clone()
        };
        let plain = Values {
            colour: ColorAdjust::default(),
            warmth: 0.0,
            ..now
        };
        undo(&screen, &now, &plain);
    }
}

/// What one read-back is of.
#[derive(Debug, Clone, PartialEq)]
pub enum Proof {
    /// A level the screen or Windows reports.
    Level(Control),
    /// The curve on the graphics card.
    Curve,
    /// The colour or HDR profile Windows uses for the screen (its name).
    Profile(String),
}

/// What the read-back found for each thing the calibration set on
/// `screen`: `now`'s values, the `controls` its tests moved and the
/// `profile` kept (empty: none). Asks the screen: off the UI thread.
pub fn prove(
    screen: &Screen,
    now: &Values,
    controls: &[Control],
    profile: &str,
) -> Vec<(Proof, Checked)> {
    let fake = with_fake(|f| f.clone());
    let mut out: Vec<(Proof, Checked)> = Vec::new();
    let mut curve = false;
    for &control in controls {
        if out.iter().any(|(p, _)| *p == Proof::Level(control)) {
            continue;
        }
        let slot = match control {
            Control::Brightness => 0,
            Control::Contrast => 1,
            Control::Sharpness => 2,
            Control::Panel => 3,
            Control::Black | Control::Gamma | Control::Warmth => {
                curve = true;
                continue;
            }
            _ => continue,
        };
        let read = match &fake {
            Some(f) => f.levels.get(&screen.id).and_then(|l| l[slot]),
            None => match slot {
                0 => dc::levels(screen.hmonitor).0.map(|v| v.1),
                1 => dc::levels(screen.hmonitor).1.map(|v| v.1),
                2 => dc::sharpness(screen.hmonitor).map(|v| v.1),
                _ => screen.panel.as_ref().and_then(|i| {
                    vanta_core::panel_brightness::levels()
                        .into_iter()
                        .find(|(n, _)| n == i)
                        .map(|(_, v)| u32::from(v))
                }),
            },
        };
        let set = now.get(control).round() as u32;
        out.push((Proof::Level(control), check_level(set, read)));
    }
    if curve {
        let read = match &fake {
            Some(f) => f.ramps.get(&screen.id).copied(),
            None => dc::read_ramp(&screen.device),
        };
        let checked = match read {
            Some(r) if same_ramp(&curve_of(screen, &now.colour), &r) => Checked::Took,
            Some(_) => Checked::Other,
            None => Checked::Silent,
        };
        out.push((Proof::Curve, checked));
    }
    if !profile.is_empty() {
        let read = match &fake {
            Some(f) => f.profiles.get(&screen.id).cloned(),
            None if screen.can.hdr => screen.hdr.and_then(|h| crate::hdr_cal::default_profile(&h)),
            None => dc::default_profile(&screen.id),
        };
        let checked = match read {
            Some(r) if r.eq_ignore_ascii_case(profile) => Checked::Took,
            Some(_) => Checked::Other,
            None => Checked::Silent,
        };
        out.push((Proof::Profile(profile.to_owned()), checked));
    }
    out
}

/// A screen for tests: `name` at `rect`, with what it `can`.
pub fn fake_screen(n: usize, name: &str, rect: [i32; 4], can: Can) -> Screen {
    Screen {
        id: format!(r"MONITOR\TST{n:04}\{{4d36e96e-e325-11ce-bfc1-08002be10318}}\{n:04}"),
        device: format!(r"\\.\DISPLAY{}", n + 1),
        number: u32::try_from(n).unwrap_or(0) + 1,
        name: name.to_owned(),
        built_in: false,
        primary: n == 0,
        rect,
        hmonitor: n as isize + 1,
        hdr: None,
        panel: can
            .panel
            .map(|_| format!(r"DISPLAY\TST{n:04}\4&0&UID{n}_0")),
        can,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of what waits the latest of each level goes on, and whoever waits for
    /// it is told after.
    #[test]
    fn the_latest_of_each_level_goes_on() {
        let (tell, told) = channel();
        let put = |level: Level, v: u32| Job::Put(level, v, String::new());
        let mut rest = vec![
            put(Level::Contrast(1), 40),
            Job::Tell(tell),
            put(Level::Brightness(1), 30),
            put(Level::Brightness(2), 10),
        ]
        .into_iter();
        let (latest, waiting) = gathered(put(Level::Brightness(1), 20), || rest.next());
        let latest: Vec<((u8, String), u32)> =
            latest.iter().map(|(l, v, _)| (l.key(), *v)).collect();
        assert_eq!(
            latest,
            [
                ((1, "1".to_owned()), 40),
                ((0, "1".to_owned()), 30),
                ((0, "2".to_owned()), 10),
            ]
        );
        assert_eq!(waiting.len(), 1);
        assert!(told.try_recv().is_err(), "not before they are on");
    }

    /// One test at a time uses the fake screens.
    static ONE: Mutex<()> = Mutex::new(());

    #[test]
    fn what_is_put_on_is_logged_and_read_back_as_taken() {
        let _one = ONE.lock_safe();
        let can = Can {
            brightness: Some((0, 50, 100)),
            contrast: Some((0, 75, 100)),
            ..Can::default()
        };
        let screen = fake_screen(0, "Left", [0, 0, 1920, 1080], can);
        use_fake(Some(Fake::new(vec![screen.clone()])));
        let start = Values::of(&can, ColorAdjust::default());
        let mut now = start;
        now.set(Control::Brightness, 62.0);
        put(&screen, Control::Brightness, &now);
        now.set(Control::Gamma, 1.1);
        put(&screen, Control::Gamma, &now);
        let controls = [Control::Brightness, Control::Contrast, Control::Gamma];
        let proved = prove(&screen, &now, &controls, "");
        assert_eq!(
            proved,
            [
                (Proof::Level(Control::Brightness), Checked::Took),
                (Proof::Level(Control::Contrast), Checked::Took),
                (Proof::Curve, Checked::Took),
            ]
        );
        let log = with_fake(|f| f.log.clone()).unwrap_or_default();
        assert_eq!(log, ["brightness 62", "curve 1.10 +0 +0"]);
        use_fake(None);
    }

    /// A level or a curve that was refused was dropped without a word.
    #[test]
    fn what_a_screen_refuses_is_kept_until_it_takes_it() {
        let _one = ONE.lock_safe();
        let can = Can {
            brightness: Some((0, 50, 100)),
            ..Can::default()
        };
        let screen = fake_screen(0, "Left", [0, 0, 1920, 1080], can);
        let mut fake = Fake::new(vec![screen.clone()]);
        fake.refuses = true;
        use_fake(Some(fake));
        let told = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = std::sync::Arc::clone(&told);
        on_refused(move || {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        let times = || told.load(std::sync::atomic::Ordering::Relaxed);
        let mut now = Values::of(&can, ColorAdjust::default());
        now.set(Control::Brightness, 62.0);
        put(&screen, Control::Brightness, &now);
        put(&screen, Control::Brightness, &now);
        now.set(Control::Warmth, 20.0);
        put(&screen, Control::Warmth, &now);
        assert_eq!(refused(&screen), [Control::Brightness, Control::Gamma]);
        assert_eq!(times(), 2, "once for each");
        with_fake(|f| f.refuses = false);
        put(&screen, Control::Brightness, &now);
        assert_eq!(refused(&screen), [Control::Gamma]);
        assert_eq!(times(), 3);
        *ON_REFUSED.lock_safe() = None;
        use_fake(None);
    }

    #[test]
    fn a_calibration_is_another_screens_only_when_both_are_named() {
        assert!(of_another("Studio Display", "Projector"));
        assert!(!of_another("Studio Display", "Studio Display"));
        // No name of its own, then or now: it may be the same.
        assert!(!of_another("", "Projector"));
        assert!(!of_another("DISPLAY1", "Projector"));
        assert!(!of_another("Studio Display", "DISPLAY12"));
        assert!(of_another("DISPLAY PRO 4", "Projector"));
    }

    #[test]
    fn a_screen_that_takes_nothing_is_found_out() {
        let _one = ONE.lock_safe();
        let can = Can {
            brightness: Some((0, 50, 100)),
            ..Can::default()
        };
        let screen = fake_screen(0, "Left", [0, 0, 1920, 1080], can);
        let mut fake = Fake::new(vec![screen.clone()]);
        fake.deaf = true;
        use_fake(Some(fake));
        let mut now = Values::of(&can, ColorAdjust::default());
        now.set(Control::Brightness, 62.0);
        put(&screen, Control::Brightness, &now);
        now.set(Control::Black, 5.0);
        put(&screen, Control::Black, &now);
        let proved = prove(
            &screen,
            &now,
            &[Control::Brightness, Control::Black],
            "VANTA-1.icm",
        );
        assert_eq!(
            proved,
            [
                (Proof::Level(Control::Brightness), Checked::Reports(50)),
                (Proof::Curve, Checked::Silent),
                (Proof::Profile("VANTA-1.icm".into()), Checked::Silent),
            ]
        );
        use_fake(None);
    }
}
