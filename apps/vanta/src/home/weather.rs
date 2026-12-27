//! VANTA's weather (`04` S3) as it runs: the settings, the forecast and
//! its refresh, and how the bar shows it (`_dev/decisions.md`).
//!
//! One timer: the forecast is asked for again 30 minutes after it was
//! read, and only while something shows the weather (the bars, the
//! editor's preview, the popover) and it is on for a place; shown again
//! after that, it is asked for at once. After a failure the next try is
//! 2 minutes later, or when the service says. Open-Meteo is asked off the
//! UI thread; the answer comes back to it. The last forecast is kept in
//! VANTA's data folder (`weather.json`) and shown at start; more than an
//! hour old it shows faded, more than three not at all.
//!
//! The place is a city the user searched for by name, or Windows' location
//! read once when the user asks ("Use my location"); nothing is located
//! otherwise, and no place is written to the log.
//!
//! `#![allow(unsafe_code)]`: the region's measurement system comes from
//! Win32.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::clock::{Clock, Plate};
use vanta_core::weather::{self as model, Age, Condition, Forecast, Place, Weather};
use vanta_ui::glass::{Backdrop, Material, Plate as GlassPlate};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::{space, Theme, TEXT_PRIMARY};
use vanta_ui::widgets::Context;
use vanta_ui::Ui;
use windows::core::{Result, PCWSTR};
use windows::Devices::Geolocation::{GeolocationAccessStatus, Geolocator};
use windows::Foundation::TimeSpan;
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_IMEASURE};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::ContainerVisual;
use windows_numerics::Vector3;

use super::clock_face::{self as face, Drawn, Mark, Role, Type};
use crate::i18n::tr;

// His picture at a 48-DIP bar (`_dev/decisions.md`, S3 gate).

/// The picture's box.
pub const PICTURE: f32 = 26.0;
/// How tall the temperature's figures stand.
const FIGURES: f32 = 10.2;
/// The condition's size against the temperature's.
const WORDS: f32 = 0.63;
/// From the figures' foot to the top of the condition's letters.
const LEADING: f32 = 4.8;
/// From the picture to the text, in every style.
const TEXT_GAP: f32 = space::SCALE[3];
/// At each end, as the clock's.
const END_ROOM: f32 = space::SCALE[2];
/// How high the picture rises on hover, and for how long, seconds.
const LIFT: f32 = space::SCALE[0];
const LIFT_TIME: f32 = 0.6;
/// A faded reading's opacity.
pub const FADED: f32 = 0.6;

/// Something that shows the weather, told when the forecast or the
/// settings change; it answers whether it still wants to hear.
type Listener = Box<dyn Fn() -> bool>;

/// What became of asking for the forecast.
#[derive(Debug)]
enum Failed {
    /// No answer: no internet, or the service is down.
    Offline,
    /// Busy or failing: try again after this many seconds, when it says.
    Busy(Option<u64>),
    /// Not what was asked for.
    Unreadable,
}

#[derive(Default)]
struct State {
    weather: Option<Weather>,
    /// The last forecast, from the disk at first.
    forecast: Option<Forecast>,
    loaded: bool,
    ui: Weak<Ui>,
    /// The refresh timer's generation: a timer of an older one does
    /// nothing.
    generation: u64,
    waiting: bool,
    fetching: bool,
    /// After a failure, nothing is asked before this (seconds since 1970).
    resting_until: i64,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
    /// A forecast and a time shown in place of the real ones (pictures).
    pinned: Option<(Forecast, i64)>,
    /// What "Use my location" is waiting to tell.
    locating: Option<Box<dyn FnOnce(Option<Place>)>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

thread_local! {
    /// The weather [`as_if`] draws in place of the saved one.
    static AS_IF: RefCell<Option<Weather>> = const { RefCell::new(None) };
}

/// Puts back what [`AS_IF`] held, however `as_if`'s work ends.
struct Restore(Option<Weather>);

impl Drop for Restore {
    fn drop(&mut self) {
        let before = self.0.take();
        let _ = AS_IF.try_with(|a| *a.borrow_mut() = before);
    }
}

/// Runs `f` with `w` taken for the saved weather: a kit's card draws its
/// weather by the weather's own painter (`04` S7).
pub fn as_if<T>(w: &Weather, f: impl FnOnce() -> T) -> T {
    let _restore = Restore(AS_IF.with(|a| a.replace(Some(w.clamped()))));
    f()
}

/// The weather as saved.
pub fn settings() -> Weather {
    if let Some(w) = AS_IF.with(|a| a.borrow().clone()) {
        return w;
    }
    if let Some(w) = STATE.with(|s| s.borrow().weather.clone()) {
        return w;
    }
    let w = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir).weather)
        .unwrap_or_default()
        .clamped();
    STATE.with(|s| s.borrow_mut().weather = Some(w.clone()));
    w
}

/// Saves `change` to the weather; everything that shows it follows.
pub fn set(change: impl FnOnce(&mut Weather)) {
    let before = settings();
    let mut w = before.clone();
    change(&mut w);
    let w = w.clamped();
    if let Some(dir) = vanta_core::paths::data_dir() {
        let mut s = vanta_core::settings::load_settings(&dir);
        s.weather = w.clone();
        if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
            crate::log::error("weather", &e);
        }
    }
    STATE.with(|s| s.borrow_mut().weather = Some(w.clone()));
    if (before.on, &before.place) != (w.on, &w.place) {
        // Another place, or turned on: asked for at once.
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.generation += 1;
            s.waiting = false;
            s.resting_until = 0;
        });
    }
    changed(rebuilt(&before, &w));
}

/// Whether the weather's surfaces are made again from `before` to
/// `after`: it came or went, or its glass plate changed.
fn rebuilt(before: &Weather, after: &Weather) -> bool {
    let made = |w: &Weather| (w.on, w.plate, w.plate_padding, w.plate_radius);
    made(before) != made(after)
}

/// The settings or the forecast changed (`moved`: the bars build their
/// contents again).
pub fn changed(moved: bool) {
    if moved {
        super::bar::restyle();
    }
    tell();
    arm();
}

/// Reads the settings again (they were written elsewhere).
pub fn reload() {
    STATE.with(|s| s.borrow_mut().weather = None);
}

/// Whether the bars show the weather.
pub fn shown() -> bool {
    settings().on
}

/// Whether the region's measurement system is the U.S. one.
fn windows_us() -> bool {
    let mut buf = [0u16; 4];
    // SAFETY: a null locale name is the user's; `buf` is ours for the call.
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_IMEASURE, Some(&mut buf)) };
    n > 1 && buf[0] == u16::from(b'1')
}

/// Whether temperatures show in °F.
pub fn fahrenheit() -> bool {
    settings().unit.fahrenheit(windows_us())
}

/// The time now, seconds since 1970 (the pinned one for pictures).
pub fn unix_now() -> i64 {
    if let Some((_, at)) = STATE.with(|s| s.borrow().pinned.clone()) {
        return at;
    }
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Shows `forecast` at `at` in place of the real ones from here on, or
/// the real ones again (pictures; nothing is asked meanwhile).
pub fn pin(pinned: Option<(Forecast, i64)>) {
    STATE.with(|s| s.borrow_mut().pinned = pinned);
}

fn cache_path() -> Option<std::path::PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join("weather.json"))
}

/// The last forecast for the chosen place, whatever its age.
pub fn forecast() -> Option<Forecast> {
    if let Some((f, _)) = STATE.with(|s| s.borrow().pinned.clone()) {
        return Some(f);
    }
    let place = settings().place?;
    let loaded = STATE.with(|s| s.borrow().loaded);
    if !loaded {
        let kept = cache_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str::<Forecast>(&t).ok());
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.loaded = true;
            if s.forecast.is_none() {
                s.forecast = kept;
            }
        });
    }
    STATE
        .with(|s| s.borrow().forecast.clone())
        .filter(|f| f.is_for(&place))
}

/// The forecast as it shows now: none when it is too old.
pub fn reading() -> Option<Forecast> {
    forecast().filter(|f| model::age(f.read, unix_now()) != Age::Gone)
}

/// Whether the weather shows faded: its reading more than an hour old,
/// or none ("--°", offline or with no place), so its cloud is not read
/// as the sky's.
pub fn faded() -> bool {
    reading().is_none_or(|f| model::age(f.read, unix_now()) == Age::Stale)
}

/// Starts the refresh on `ui`'s thread.
pub fn start(ui: &Rc<Ui>) {
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(ui));
    again();
}

/// The PC woke: the wait for the next refresh stood still with it.
pub fn woke() {
    again();
}

/// Waits anew: a wait begun before is void (its timer went with the UI it
/// was set on, or slept).
fn again() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.generation += 1;
        s.waiting = false;
    });
    arm();
}

/// `f` hears every change until it answers false; the refresh starts if
/// it had not.
pub fn listen(f: impl Fn() -> bool + 'static) -> u64 {
    let id = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.next_listener += 1;
        let id = s.next_listener;
        s.listeners.push((id, Box::new(f)));
        id
    });
    arm();
    id
}

/// `id` hears no more.
pub fn forget(id: u64) {
    // One dropped as the thread ends: the listeners may be gone.
    let _ = STATE.try_with(|s| s.borrow_mut().listeners.retain(|(i, _)| *i != id));
}

/// How many hear now (tests).
pub fn heard_by() -> usize {
    STATE.with(|s| s.borrow().listeners.len())
}

/// Tells every listener; those that answer false are forgotten.
fn tell() {
    let listeners = STATE.with(|s| std::mem::take(&mut s.borrow_mut().listeners));
    let mut kept = Vec::new();
    for (id, f) in listeners {
        if f() {
            kept.push((id, f));
        }
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        // Those that listened while they were told stay too.
        kept.append(&mut s.listeners);
        s.listeners = kept;
    });
}

/// Sets the timer for the next refresh, or asks now, while someone shows
/// the weather for a place.
fn arm() {
    let w = settings();
    let (ui, generation, idle) = STATE.with(|s| {
        let s = s.borrow();
        let idle = s.waiting
            || s.fetching
            || s.listeners.is_empty()
            || s.pinned.is_some()
            || !w.on
            || w.place.is_none();
        (s.ui.upgrade(), s.generation, idle)
    });
    let Some(ui) = ui else {
        return;
    };
    if idle {
        return;
    }
    let now = unix_now();
    let resting = STATE.with(|s| s.borrow().resting_until);
    let delay = if resting > now {
        u64::try_from(resting - now).unwrap_or(0)
    } else {
        forecast().map_or(0, |f| model::until_refresh(f.read, now))
    };
    if delay == 0 {
        fetch();
        return;
    }
    STATE.with(|s| s.borrow_mut().waiting = true);
    let fire = move || {
        let current = STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.generation != generation {
                return false;
            }
            s.waiting = false;
            true
        });
        if current {
            arm();
        }
    };
    if let Err(e) = ui.after(Duration::from_secs(delay), fire) {
        crate::log::error("weather", &e);
        STATE.with(|s| s.borrow_mut().waiting = false);
    }
}

/// The text at `url`, asked as VANTA.
fn get(url: &str) -> std::result::Result<String, Failed> {
    let agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_per_read(Some(Duration::from_secs(12)))
        .user_agent("VANTA")
        // An error status is read here, for what it says about waiting.
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut answer = agent.get(url).call().map_err(|_| Failed::Offline)?;
    let status = answer.status().as_u16();
    if status == 429 || status >= 500 {
        let said = answer
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());
        return Err(Failed::Busy(said));
    }
    if !(200..300).contains(&status) {
        return Err(Failed::Unreadable);
    }
    answer
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_to_string()
        .map_err(|_| Failed::Unreadable)
}

/// Asks for the place's forecast off the UI thread.
fn fetch() {
    let Some(place) = settings().place else {
        return;
    };
    let Some(ui) = STATE.with(|s| s.borrow().ui.upgrade()) else {
        return;
    };
    let poster = match ui.poster() {
        Ok(p) => p,
        Err(e) => {
            crate::log::error("weather", &e);
            return;
        }
    };
    STATE.with(|s| s.borrow_mut().fetching = true);
    let generation = STATE.with(|s| s.borrow().generation);
    let started = std::thread::Builder::new()
        .name("vanta-weather".into())
        .spawn(move || {
            let read = unix_now();
            let got = get(&model::forecast_url(&place)).and_then(|text| {
                model::parse_forecast(&text, &place, read).map_err(|_| Failed::Unreadable)
            });
            poster.post(move || fetched(got, generation));
        });
    if let Err(e) = started {
        crate::log::error("weather", &e);
        STATE.with(|s| s.borrow_mut().fetching = false);
    }
}

/// The answer came back to the UI thread.
fn fetched(got: std::result::Result<Forecast, Failed>, generation: u64) {
    let current = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.fetching = false;
        s.generation == generation
    });
    if !current {
        // The place changed meanwhile: asked for again.
        arm();
        return;
    }
    let now = unix_now();
    match got {
        Ok(f) => {
            if let Some(path) = cache_path() {
                match serde_json::to_string(&f) {
                    Ok(text) => {
                        if let Err(e) = std::fs::write(path, text) {
                            crate::log::error("weather", &e);
                        }
                    }
                    Err(e) => crate::log::error("weather", &e),
                }
            }
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.forecast = Some(f);
                s.resting_until = 0;
            });
        }
        Err(failed) => {
            let wait = match failed {
                Failed::Busy(Some(said)) => said.max(model::RETRY),
                Failed::Offline | Failed::Busy(None) | Failed::Unreadable => model::RETRY,
            };
            crate::log::info(&format!(
                "weather: no forecast ({failed:?}); again in {wait} s"
            ));
            STATE.with(|s| s.borrow_mut().resting_until = now + wait as i64);
        }
    }
    changed(false);
}

/// Error kinds of the search, as the editor tells them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchFailed {
    Offline,
    Unreadable,
}

/// The places called `query`, told to `done` on the UI thread.
pub fn search(
    query: &str,
    done: impl FnOnce(std::result::Result<Vec<Place>, SearchFailed>) + 'static,
) {
    let Some(ui) = Ui::current() else {
        done(Err(SearchFailed::Offline));
        return;
    };
    let poster = match ui.poster() {
        Ok(p) => p,
        Err(e) => {
            crate::log::error("weather", &e);
            done(Err(SearchFailed::Offline));
            return;
        }
    };
    let arabic = crate::i18n::is_arabic();
    let url = model::search_url(query, if arabic { "ar" } else { "en" });
    let separator = if arabic { "، " } else { ", " };
    // `done` stays on this thread; the worker sends back what it found.
    let key = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.next_listener += 1;
        s.next_listener
    });
    SEARCHES.with(|d| d.borrow_mut().push((key, Box::new(done))));
    let started = std::thread::Builder::new()
        .name("vanta-weather-search".into())
        .spawn(move || {
            let found = match get(&url) {
                Ok(text) => model::parse_places(&text, separator).ok_or(SearchFailed::Unreadable),
                Err(Failed::Unreadable) => Err(SearchFailed::Unreadable),
                Err(_) => Err(SearchFailed::Offline),
            };
            poster.post(move || searched(key, found));
        });
    if let Err(e) = started {
        crate::log::error("weather", &e);
        searched(key, Err(SearchFailed::Offline));
    }
}

/// What the searches are waiting to tell.
type Searched = Box<dyn FnOnce(std::result::Result<Vec<Place>, SearchFailed>)>;

thread_local! {
    static SEARCHES: RefCell<Vec<(u64, Searched)>> = RefCell::default();
}

fn searched(key: u64, found: std::result::Result<Vec<Place>, SearchFailed>) {
    let done = SEARCHES.with(|d| {
        let mut d = d.borrow_mut();
        d.iter().position(|(k, _)| *k == key).map(|i| d.remove(i).1)
    });
    if let Some(done) = done {
        done(found);
    }
}

/// Reads Windows' location once ("Use my location"); `done` is told the
/// place (none when Windows refused or could not tell) on the UI thread.
/// Windows asks the user for the permission (Muelle's: asked from the UI
/// thread, waited for off it).
pub fn locate(done: impl FnOnce(Option<Place>) + 'static) {
    let Some(ui) = Ui::current() else {
        done(None);
        return;
    };
    let (poster, access) = match (ui.poster(), Geolocator::RequestAccessAsync()) {
        (Ok(p), Ok(a)) => (p, a),
        _ => {
            done(None);
            return;
        }
    };
    let busy = STATE.with(|s| s.borrow().locating.is_some());
    STATE.with(|s| s.borrow_mut().locating = Some(Box::new(done)));
    if busy {
        return;
    }
    let started = std::thread::Builder::new()
        .name("vanta-weather-place".into())
        .spawn(move || {
            let place = (|| -> Option<Place> {
                if access.join().ok()? != GeolocationAccessStatus::Allowed {
                    return None;
                }
                let locator = Geolocator::new().ok()?;
                // A fix up to 5 minutes old, within 15 seconds (Muelle's).
                let at = locator
                    .GetGeopositionAsyncWithAgeAndTimeout(
                        TimeSpan {
                            Duration: 5 * 60 * 10_000_000,
                        },
                        TimeSpan {
                            Duration: 15 * 10_000_000,
                        },
                    )
                    .ok()?
                    .join()
                    .ok()?;
                let p = at.Coordinate().ok()?.Point().ok()?.Position().ok()?;
                let place = Place {
                    name: String::new(),
                    region: String::new(),
                    latitude: p.Latitude,
                    longitude: p.Longitude,
                    mine: true,
                };
                place.valid().then(|| place.rounded())
            })();
            poster.post(move || located(place));
        });
    if started.is_err() {
        located(None);
    }
}

fn located(place: Option<Place>) {
    if let Some(done) = STATE.with(|s| s.borrow_mut().locating.take()) {
        done(place);
    }
}

/// The place's name as shown.
pub fn place_name(p: &Place) -> String {
    if p.mine {
        tr("My location").to_owned()
    } else {
        p.name.clone()
    }
}

/// `hour`:`minute` as the clock shows the time (24 hours or 12, as the
/// clock's).
pub fn clock_text(hour: u32, minute: u32) -> String {
    if super::clock::settings().hour24(super::clock::windows_h24()) {
        format!("{hour:02}:{minute:02}")
    } else {
        let words = super::clock::words();
        let h = match hour % 12 {
            0 => 12,
            h => h,
        };
        let half = if hour < 12 { words.am } else { words.pm };
        format!("{h}:{minute:02} {half}")
    }
}

/// When `time` was on this computer's clock.
pub fn here(time: i64) -> String {
    use chrono::{Local, TimeZone, Timelike};
    match Local.timestamp_opt(time, 0).single() {
        Some(t) => clock_text(t.hour(), t.minute()),
        None => String::new(),
    }
}

/// The text and the plate as the clock's painter takes them.
pub fn as_clock(w: &Weather) -> Clock {
    Clock {
        font: w.font.clone(),
        weight: w.weight,
        plate: w.plate,
        plate_colour: w.plate_colour,
        plate_padding: w.plate_padding,
        plate_radius: w.plate_radius,
        ..Clock::default()
    }
}

/// How the weather is laid out on a bar.
pub struct Laid {
    pub drawn: Drawn,
    /// The picture's box: its left, its top and its size.
    pub picture: Option<(f32, f32, f32)>,
    /// What the picture shows: the condition, by day.
    pub sky: (Condition, bool),
}

/// The weather laid out on a surface of `cx`'s theme `depth` deep.
pub fn lay(cx: &Context, depth: f32) -> Laid {
    let w = settings();
    let k = (depth / face::HEIGHT).max(0.1);
    let arabic = crate::i18n::is_arabic();
    let rtl = cx.direction == Direction::Rtl;
    let clock = as_clock(&w);
    let measure = face::measurer(&clock, Rc::clone(&cx.text), arabic);
    let fahrenheit = fahrenheit();
    let (temperature, words, sky) = match reading() {
        Some(f) => (
            model::temperature(f.now.celsius, fahrenheit),
            tr(f.now.condition.words(f.now.day)).to_owned(),
            (f.now.condition, f.now.day),
        ),
        None => (
            model::NO_TEMPERATURE.to_owned(),
            tr(if w.place.is_none() {
                "Choose a place"
            } else {
                "Offline"
            })
            .to_owned(),
            (Condition::Cloudy, true),
        ),
    };
    let ink = super::clock::rgb(cx.colour(TEXT_PRIMARY));
    // Auto: Windows' own weather's, both lines regular (his picture: the
    // temperature's ink as Segoe UI 400's, 58 px wide, not 600's 61).
    let weight = w.weight.value().unwrap_or(400);
    let size = f32::from(w.size) / 100.0;
    let words_size = f32::from(w.words_size) / 100.0;
    let probe = Type {
        size: 20.0,
        weight,
        role: Role::Time,
    };
    let per_cap = 20.0 / measure("0", probe).cap.max(0.1);
    let t_ty = Type {
        size: per_cap * FIGURES * k * size,
        ..probe
    };
    let w_ty = Type {
        size: per_cap * FIGURES * k * WORDS * words_size,
        weight,
        role: Role::Date,
    };
    let picture = PICTURE * k * size;
    let middle = depth / 2.0;
    let style = w.style;
    let t_ink = measure(&temperature, t_ty);
    let w_ink = measure(&words, w_ty);
    let mut x = END_ROOM * k;
    let mut marks = Vec::new();
    let mut pic = None;
    if style.has_picture() {
        pic = Some((x, middle - picture / 2.0, picture));
        x += picture;
        if style.has_temperature() {
            x += TEXT_GAP * k;
        }
    }
    let mut text_w = 0.0;
    if style.has_temperature() {
        let (t_base, w_base) = if style.has_words() {
            let base = middle;
            (base, base + LEADING * k + w_ink.cap)
        } else {
            (middle + t_ink.cap / 2.0, 0.0)
        };
        text_w = t_ink.width;
        if style.has_words() {
            text_w = text_w.max(w_ink.width);
        }
        // Each line starts at the picture's side (here, left to right:
        // the whole is mirrored below in Arabic).
        let at = |_: f32| x;
        marks.push(Mark::Text {
            text: temperature.clone(),
            x: at(t_ink.width),
            base: t_base,
            ty: t_ty,
            rgb: w.temperature_colour.unwrap_or(ink),
            alpha: 1.0,
        });
        if style.has_words() {
            marks.push(Mark::Text {
                text: words.clone(),
                x: at(w_ink.width),
                base: w_base,
                ty: w_ty,
                rgb: w.words_colour.unwrap_or(ink),
                alpha: 1.0,
            });
        }
    }
    let width = x + text_w + END_ROOM * k;
    // Right to left: the picture leads at the right.
    if rtl {
        pic = pic.map(|(px, py, s)| (width - px - s, py, s));
        for m in &mut marks {
            if let Mark::Text { x, text, ty, .. } = m {
                let wd = measure(text, *ty).width;
                *x = width - *x - wd;
            }
        }
    }
    let ink_h = if style.has_words() {
        FIGURES * k * size + LEADING * k + w_ink.cap * 1.5
    } else if style.has_temperature() {
        t_ink
            .cap
            .max(if style.has_picture() { picture } else { 0.0 })
    } else {
        picture
    };
    let plate = plate(&w, depth, width, ink_h, k);
    Laid {
        drawn: Drawn {
            width,
            height: depth,
            plate,
            marks,
            cards: Vec::new(),
        },
        picture: pic,
        sky,
    }
}

/// The plate behind it: the clock's, 3 DIP in from its ends, the chosen
/// room above and below the ink.
fn plate(
    w: &Weather,
    depth: f32,
    width: f32,
    ink_h: f32,
    k: f32,
) -> Option<(f32, f32, f32, f32, f32)> {
    if w.plate == Plate::None {
        return None;
    }
    let h = (ink_h + 2.0 * f32::from(w.plate_padding) * k).clamp(24.0 * k, depth - 6.0 * k);
    Some((
        3.0 * k,
        (depth - h) / 2.0,
        (width - 6.0 * k).max(1.0),
        h,
        f32::from(w.plate_radius) * k,
    ))
}

/// How wide the weather is on a bar `depth` deep: a whole number of
/// `cx`'s pixels, as the clock's.
pub fn width(cx: &Context, depth: f32) -> f32 {
    let w = lay(cx, depth).drawn.width;
    let scale = cx.scale.max(0.1);
    (w * scale - 0.001).ceil() / scale
}

/// Draws the text and a solid plate in a box `h` deep on `dc`.
pub fn paint(cx: &Context, dc: &ID2D1DeviceContext, h: f32) -> Result<()> {
    let w = settings();
    let laid = lay(cx, h);
    let solid = matches!(w.plate, Plate::Glass(vanta_core::bar_look::Glass::Solid));
    let clock = as_clock(&w);
    let fill = solid.then(|| face::plate_fill(&clock, cx.theme == Theme::Light));
    face::paint(
        dc,
        &laid.drawn,
        &clock,
        &cx.text,
        crate::i18n::is_arabic(),
        fill,
    )
}

/// Where the picture is on a bar `h` deep: its left, top and size.
pub fn picture_at(cx: &Context, h: f32) -> Option<(f32, f32, f32)> {
    lay(cx, h).picture
}

/// Draws the picture in a square of `size` at the corner of `dc`.
pub fn paint_picture(cx: &Context, dc: &ID2D1DeviceContext, size: f32) -> Result<()> {
    let (condition, day) = lay(cx, size.max(1.0)).sky;
    super::weather_icons::paint(
        dc,
        condition,
        day,
        cx.theme == Theme::Light,
        (0.0, 0.0),
        size,
    )
}

/// The weather's glass plate, when it has one other than Solid (which
/// its painter draws), under what is in `holder`.
pub fn glass(
    cx: &Context,
    holder: &ContainerVisual,
    h: f32,
    backdrop: Backdrop,
) -> Result<Option<GlassPlate>> {
    let w = settings();
    let Plate::Glass(g) = w.plate else {
        return Ok(None);
    };
    if g == vanta_core::bar_look::Glass::Solid {
        return Ok(None);
    }
    let Some((x, y, pw, ph, r)) = lay(cx, h).drawn.plate else {
        return Ok(None);
    };
    let plate = GlassPlate::new(
        &cx.ui,
        Material::new(super::bar_parts::kind(g)),
        backdrop,
        r,
        cx.theme,
        cx.scale,
    )?;
    plate.show_shadow(false)?;
    plate.set_size(&cx.ui, pw, ph)?;
    plate.visual().SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
    holder.Children()?.InsertAtBottom(plate.visual())?;
    Ok(Some(plate))
}

/// The picture rises and settles (the pointer came onto the weather);
/// nothing with reduced motion.
pub fn lift(
    cx: &Context,
    picture: &windows::UI::Composition::SpriteVisual,
    top: f32,
) -> Result<()> {
    let motion = cx.ui.motion();
    if motion.reduced() {
        return Ok(());
    }
    let a = motion.keyframes(LIFT_TIME, &[(0.0, top), (0.35, top - LIFT), (1.0, top)])?;
    picture.StartAnimation(windows::core::h!("Offset.Y"), &a)?;
    Ok(())
}

/// What the weather's tooltip says.
pub fn tooltip() -> String {
    let w = settings();
    let Some(place) = w.place.as_ref() else {
        return tr("Choose a place for the weather: right-click.").to_owned();
    };
    let name = place_name(place);
    let Some(f) = reading() else {
        return format!("{name}\n{}", tr("Offline: no reading yet."));
    };
    let fahrenheit = fahrenheit();
    let mut lines = vec![
        name,
        format!(
            "{} · {}",
            model::temperature(f.now.celsius, fahrenheit),
            tr(f.now.condition.words(f.now.day))
        ),
    ];
    if let Some(feels) = f.now.feels_like {
        lines.push(format!(
            "{} {}",
            tr("Feels like"),
            model::temperature(feels, fahrenheit)
        ));
    }
    lines.push(format!("{} {}", tr("Read at"), here(f.read)));
    lines.join("\n")
}

/// Opens VANTA's settings at the weather's options (its right-click, a
/// click with no place).
pub fn edit() {
    let Some(app) = super::App::running() else {
        return;
    };
    if let Err(e) = app.open_settings() {
        crate::log::error("weather", &e);
        return;
    }
    if let Some(window) = app.settings() {
        if let Some(i) = window.option("VANTA's weather", "Aesthetics") {
            if let Err(e) = window.jump(i) {
                crate::log::error("weather", &e);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wait lives in the UI it was set on: with that gone, or after a
    /// sleep, another begins.
    #[test]
    fn waking_or_another_ui_begins_the_wait_anew() {
        let before = STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.waiting = true;
            s.generation
        });
        woke();
        STATE.with(|s| {
            let s = s.borrow();
            assert!(!s.waiting, "it is not taken for waiting still");
            assert_ne!(s.generation, before, "the old wait's end is void");
        });
    }

    #[test]
    fn a_clock_text_has_its_hours() {
        // As the clock's settings say; both forms are whole.
        let t = clock_text(7, 5);
        assert!(t == "07:05" || t.starts_with("7:05"), "{t}");
    }
}
