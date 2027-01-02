//! VANTA's clock (`04` S2) as it runs: the settings, the words, the time
//! Windows gives, and the ticks. One timer waits for the next minute's
//! boundary (the second's while seconds show) and is set again when it
//! fires; whoever shows the clock (the bars, the editor's preview, the
//! surface over Windows' taskbar) is told at each tick and draws the face
//! again ([`super::clock_face`]); nothing runs between ticks. A change of
//! the time or its zone, or waking, reads the time again at once.
//!
//! The flip cards turn as the compositor animates them ([`turn`]): the
//! old top half falls to the seam, then the new bottom half lands over the
//! old one (0.1.0's two halves).
//!
//! `#![allow(unsafe_code)]`: the local time, the region's time format and
//! the Hijri date come from Win32.
#![allow(unsafe_code)]

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::bar_look::Rgb;
use vanta_core::clock::{self as model, Clock, Face, Now, Words};
use vanta_ui::glass::{Backdrop, Material, Plate as GlassPlate};
use vanta_ui::layout::Direction;
use vanta_ui::tokens::{Color, Theme, TEXT_PRIMARY};
use vanta_ui::widgets::{Context, Drawing};
use vanta_ui::Ui;
use windows::core::{w, Result, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, ENUM_DATE_FORMATS_FLAGS, LOCALE_STIMEFORMAT,
};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::Vector3;

use super::bar_layout::ClockAt;
use super::clock_face::{self as face, Drawn, Half, Setting};
use crate::i18n::tr;

/// The flip's two halves, seconds: the old top falls, then the new bottom
/// lands (together within `02` §5's 420 ms).
const FALL: f32 = 0.16;
const LAND: f32 = 0.22;

/// Something that shows the clock, told at each tick: `turned` holds the
/// flip cards' figures before the tick when they changed. It answers
/// whether it still wants ticks.
type Listener = Box<dyn Fn(Option<&[String]>) -> bool>;

/// A Gregorian day (year, month, day), and a Hijri one (day, month, year).
type Day = (i32, u32, u32);
type HijriDay = (u32, u32, i32);

#[derive(Default)]
struct State {
    /// The clock as saved, within its ranges.
    clock: Option<Clock>,
    /// The Hijri date of a Gregorian day, asked of Windows once a day.
    hijri: Option<(Day, Option<HijriDay>)>,
    ui: Weak<Ui>,
    /// The tick timer's generation: a timer of an older one does nothing.
    generation: u64,
    waiting: bool,
    listeners: Vec<(u64, Listener)>,
    next_listener: u64,
    /// The flip cards' figures at the last tick.
    parts: Vec<String>,
    /// The time and its AM or PM last drawn (tests).
    painted: Option<(String, Option<String>)>,
    /// The theme's text and accent the clock was last laid out with.
    inks: Option<(Rgb, Rgb)>,
    /// A time shown in place of the time (pictures).
    pinned: Option<Now>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

thread_local! {
    /// The clock [`as_if`] draws in place of the saved one.
    static AS_IF: RefCell<Option<Clock>> = const { RefCell::new(None) };
}

/// Puts back what [`AS_IF`] held, however `as_if`'s work ends.
struct Restore(Option<Clock>);

impl Drop for Restore {
    fn drop(&mut self) {
        let before = self.0.take();
        let _ = AS_IF.try_with(|a| *a.borrow_mut() = before);
    }
}

/// Runs `f` with `c` taken for the saved clock: a kit's card draws its
/// clock by the clock's own painter (`04` S7).
pub fn as_if<T>(c: &Clock, f: impl FnOnce() -> T) -> T {
    let _restore = Restore(AS_IF.with(|a| a.replace(Some(c.clamped()))));
    f()
}

/// Whether [`as_if`] is at work.
fn pretending() -> bool {
    AS_IF.with(|a| a.borrow().is_some())
}

/// The clock as saved.
pub fn settings() -> Clock {
    if let Some(c) = AS_IF.with(|a| a.borrow().clone()) {
        return c;
    }
    if let Some(c) = STATE.with(|s| s.borrow().clock.clone()) {
        return c;
    }
    let c = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir).clock)
        .unwrap_or_default()
        .clamped();
    STATE.with(|s| s.borrow_mut().clock = Some(c.clone()));
    c
}

/// Saves `change` to the clock; everything that shows it follows.
pub fn set(change: impl FnOnce(&mut Clock)) {
    let mut c = settings();
    change(&mut c);
    let c = c.clamped();
    let before = settings();
    if let Some(dir) = vanta_core::paths::data_dir() {
        let mut s = vanta_core::settings::load_settings(&dir);
        s.clock = c.clone();
        if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
            crate::log::error("clock", &e);
        }
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.clock = Some(c.clone());
        s.parts = Vec::new();
    });
    changed(rebuilt(&before, &c));
}

/// Whether the clock's surfaces are made again from `before` to `after`:
/// it moved, or its glass plate changed.
fn rebuilt(before: &Clock, after: &Clock) -> bool {
    let made = |c: &Clock| {
        (
            c.on,
            c.place,
            c.corner,
            c.plate,
            c.plate_padding,
            c.plate_radius,
        )
    };
    made(before) != made(after)
}

/// The clock's glass plate, when it has one other than Solid (which its
/// face draws): at the face's plate, under what is in `holder`, the face
/// laid out `h` deep with its screen edge on the left (`outer_left`) or
/// right.
pub fn glass(
    cx: &Context,
    holder: &ContainerVisual,
    h: f32,
    outer_left: bool,
    backdrop: Backdrop,
    text: &SpriteVisual,
) -> Result<Option<Glass>> {
    let c = settings();
    let Some(g) = glass_of(&c) else {
        return Ok(None);
    };
    let drawn = lay_on(cx, &c, &now(), h, outer_left);
    let Some((x, y, w, ph, r)) = drawn.plate else {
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
    plate.set_size(&cx.ui, w, ph)?;
    plate.visual().SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
    holder.Children()?.InsertAtBottom(plate.visual())?;
    // The theme behind it: its text takes the theme's colours (drawn
    // again when they change) and their shadow.
    let themes = super::theme::themes();
    let (ui, sprite) = (Rc::clone(&cx.ui), text.clone());
    let theme = super::theme::Backing::new(
        &cx.ui,
        &themes,
        &plate,
        super::theme::Place::Clock,
        &[(w, ph)],
        DATE_DIMMEST,
        move |look| {
            if let Err(e) = super::theme::text_shadow(&ui, &sprite, look.is_some()) {
                crate::log::error("clock", &e);
            }
            let inks = look.map(|l| (l.text, l.accent));
            let painted = STATE.with(|s| s.borrow().inks);
            if inks != painted {
                if let Ok(poster) = ui.poster() {
                    poster.post_quiet(|| tell(None));
                }
            }
        },
    )?;
    Ok(Some(Glass {
        _plate: plate,
        _theme: theme,
    }))
}

/// The clock's glass plate and the theme behind it, kept while the clock
/// shows.
pub struct Glass {
    _plate: GlassPlate,
    _theme: Rc<super::theme::Backing>,
}

/// The material of the clock's glass plate, when it has one.
fn glass_of(c: &Clock) -> Option<vanta_core::bar_look::Glass> {
    match c.plate {
        model::Plate::Glass(g) if g != vanta_core::bar_look::Glass::Solid => Some(g),
        _ => None,
    }
}

/// Over a theme (`04` S6) the date's own colour is the time's at 72 %
/// (`clock_face`): no dimmer than this grey, the time's at its darkest (a
/// theme's text is white mixed 6 % with its tint) at 72 % over black.
pub(crate) const DATE_DIMMEST: Rgb = [173, 173, 173];

/// The clock's settings changed (`moved`: its place on the bar too): the
/// bars are laid out again or drawn again, and the ticks follow the new
/// seconds.
pub fn changed(moved: bool) {
    if moved {
        // The bars build their contents again: the layout itself is
        // unchanged.
        super::bar::restyle();
    }
    tell(None);
    restart();
    super::clock_free::stop_or_follow();
}

/// Reads the settings again (they were written elsewhere).
pub fn reload() {
    STATE.with(|s| s.borrow_mut().clock = None);
}

/// Where the clock stands on the bars.
pub fn at() -> ClockAt {
    ClockAt::of(&settings(), super::bar::direction() == Direction::Rtl)
}

/// The clock's words in the UI's language.
pub fn words() -> Words<'static> {
    Words {
        weekdays: [
            tr("Monday"),
            tr("Tuesday"),
            tr("Wednesday"),
            tr("Thursday"),
            tr("Friday"),
            tr("Saturday"),
            tr("Sunday"),
        ],
        months: [
            tr("January"),
            tr("February"),
            tr("March"),
            tr("April"),
            tr("May"),
            tr("June"),
            tr("July"),
            tr("August"),
            tr("September"),
            tr("October"),
            tr("November"),
            tr("December"),
        ],
        hijri_months: [
            tr("Muharram"),
            tr("Safar"),
            tr("Rabi al-Awwal"),
            tr("Rabi al-Thani"),
            tr("Jumada al-Ula"),
            tr("Jumada al-Akhirah"),
            tr("Rajab"),
            tr("Sha'ban"),
            tr("Ramadan"),
            tr("Shawwal"),
            tr("Dhu al-Qi'dah"),
            tr("Dhu al-Hijjah"),
        ],
        am: tr("AM"),
        pm: tr("PM"),
        presets: [tr("dddd, d MMMM"), tr("d MMMM"), tr("d/M/yyyy")],
        short_names: !crate::i18n::is_arabic(),
    }
}

/// Whether the region's time format in Windows' settings is 24 hours.
pub fn windows_h24() -> bool {
    let mut buf = [0u16; 80];
    // SAFETY: a null locale name is the user's; `buf` is ours for the call.
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_STIMEFORMAT, Some(&mut buf)) };
    if n <= 1 {
        return false;
    }
    String::from_utf16_lossy(&buf[..(n as usize - 1)]).contains('H')
}

/// The clock shows `now` in place of the time from here on, or the time
/// again (pictures beside a reference).
pub fn pin(now: Option<Now>) {
    STATE.with(|s| s.borrow_mut().pinned = now);
}

/// The time now, in the user's zone, with its Hijri day.
pub fn now() -> Now {
    if let Some(n) = STATE.with(|s| s.borrow().pinned) {
        return n;
    }
    // SAFETY: no arguments; it returns the local time.
    let t = unsafe { GetLocalTime() };
    let (year, month, day) = (i32::from(t.wYear), u32::from(t.wMonth), u32::from(t.wDay));
    Now {
        hour: u32::from(t.wHour),
        minute: u32::from(t.wMinute),
        second: u32::from(t.wSecond),
        weekday: (u32::from(t.wDayOfWeek) + 6) % 7,
        day,
        month,
        year,
        hijri: hijri(year, month, day),
    }
}

/// The milliseconds into the current second.
fn millis() -> u32 {
    // SAFETY: as in `now`.
    u32::from(unsafe { GetLocalTime() }.wMilliseconds)
}

/// The Hijri (Umm al-Qura) day of a Gregorian one, asked of Windows once
/// a day (0.1.0's).
pub(super) fn hijri(year: i32, month: u32, day: u32) -> Option<HijriDay> {
    if let Some((of, value)) = STATE.with(|s| s.borrow().hijri) {
        if of == (year, month, day) {
            return value;
        }
    }
    let date = SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDay: day as u16,
        ..Default::default()
    };
    let mut buf = [0u16; 64];
    // SAFETY: the locale and the format are NUL-terminated literals; `date`
    // and `buf` live for the call.
    let n = unsafe {
        GetDateFormatEx(
            w!("ar-SA"),
            ENUM_DATE_FORMATS_FLAGS(0),
            Some(&date),
            w!("d/M/yyyy"),
            Some(&mut buf),
            PCWSTR::null(),
        )
    };
    let value = (n > 1)
        .then(|| String::from_utf16_lossy(&buf[..(n as usize - 1)]))
        .and_then(|t| model::parse_hijri(&t));
    STATE.with(|s| s.borrow_mut().hijri = Some(((year, month, day), value)));
    value
}

/// `c` as red, green and blue.
pub fn rgb(c: Color) -> Rgb {
    let to = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    [to(c.r), to(c.g), to(c.b)]
}

/// How the clock is laid out on a surface of `cx`'s theme `depth` deep,
/// its screen edge on the left (`outer_left`) or right.
fn lay_on(cx: &Context, c: &Clock, now: &Now, depth: f32, outer_left: bool) -> Drawn {
    let words = words();
    let arabic = crate::i18n::is_arabic();
    let measure = face::measurer(c, Rc::clone(&cx.text), arabic);
    // Over a theme its text takes the theme's colours, light on its scrim.
    let themed = glass_of(c)
        .and_then(|_| super::theme::chosen_look(super::theme::Place::Clock, DATE_DIMMEST));
    let inks = themed.map(|l| (l.text, l.accent));
    STATE.with(|s| s.borrow_mut().inks = inks);
    let (ink, accent) = inks.unwrap_or((rgb(cx.colour(TEXT_PRIMARY)), rgb(cx.accent)));
    let setting = Setting {
        depth,
        arabic,
        outer_left,
        light: cx.theme == Theme::Light && themed.is_none(),
        h24: c.hour24(windows_h24()),
        words,
        ink,
        accent,
        measure: &measure,
    };
    face::lay(c, now, &setting)
}

/// How wide the clock is on a bar `depth` deep.
///
/// A whole number of `cx`'s pixels: the bar lays its elements out on
/// whole pixels, and a clock ending inside one would stand a pixel past
/// the screen's edge.
pub fn width(cx: &Context, depth: f32) -> f32 {
    let w = lay_on(cx, &settings(), &now(), depth, false).width;
    let scale = cx.scale.max(0.1);
    (w * scale - 0.001).ceil() / scale
}

/// Draws the clock now in a box `w` by `h` on `dc`.
pub fn paint(cx: &Context, dc: &ID2D1DeviceContext, h: f32, outer_left: bool) -> Result<()> {
    let c = settings();
    let n = now();
    let h24 = c.hour24(windows_h24());
    let shown = (
        model::time_text(&c, &n, h24),
        model::ampm_text(&c, &n, h24, &words()).map(str::to_owned),
    );
    if !pretending() {
        STATE.with(|s| s.borrow_mut().painted = Some(shown));
    }
    let drawn = lay_on(cx, &c, &n, h, outer_left);
    let solid = matches!(
        c.plate,
        model::Plate::Glass(vanta_core::bar_look::Glass::Solid)
    );
    let plate = solid.then(|| face::plate_fill(&c, cx.theme == Theme::Light));
    face::paint(dc, &drawn, &c, &cx.text, crate::i18n::is_arabic(), plate)
}

/// The time and its AM or PM the clock last drew (tests).
pub fn painted() -> Option<(String, Option<String>)> {
    STATE.with(|s| s.borrow().painted.clone())
}

/// What the clock's tooltip says: the full date and the time.
pub fn tooltip() -> String {
    let c = settings();
    let n = now();
    let words = words();
    let h24 = c.hour24(windows_h24());
    let long = Clock {
        date: model::DateForm::Long,
        face: Face::Large,
        ..c.clone()
    };
    let date = model::date_with(&long, &n, "dddd d MMMM yyyy", &words);
    let mut time = model::time_text(
        &Clock {
            seconds: false,
            ..c.clone()
        },
        &n,
        h24,
    );
    if let Some(a) = model::ampm_text(
        &Clock {
            ampm: model::AmPm::Same,
            ..c
        },
        &n,
        h24,
        &words,
    ) {
        time = format!("{time} {a}");
    }
    format!("{date}\n{time}")
}

/// Opens VANTA's settings at the clock's options (the clock's right-click).
pub fn edit() {
    let Some(app) = super::App::running() else {
        return;
    };
    if let Err(e) = app.open_settings() {
        crate::log::error("clock", &e);
        return;
    }
    if let Some(window) = app.settings() {
        if let Some(i) = window.option("Clock face", "Aesthetics") {
            if let Err(e) = window.jump(i) {
                crate::log::error("clock", &e);
            }
        }
    }
}

/// Starts the ticks on `ui`'s thread (again: they follow the seconds
/// shown).
pub fn start(ui: &Rc<Ui>) {
    STATE.with(|s| s.borrow_mut().ui = Rc::downgrade(ui));
    restart();
}

/// Waits for the next boundary again, dropping the timer that waited.
pub fn restart() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.generation += 1;
        s.waiting = false;
    });
    arm();
}

/// `listen` hears every tick until it answers false; the ticks start if
/// they had not.
pub fn listen(f: impl Fn(Option<&[String]>) -> bool + 'static) -> u64 {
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

/// `id` hears no more ticks.
pub fn forget(id: u64) {
    // One dropped as the thread ends: the listeners may be gone.
    let _ = STATE.try_with(|s| s.borrow_mut().listeners.retain(|(i, _)| *i != id));
}

/// How many hear now (tests).
pub fn heard_by() -> usize {
    STATE.with(|s| s.borrow().listeners.len())
}

/// Sets the timer for the next boundary, if nothing waits and someone
/// listens.
fn arm() {
    let (ui, generation) = STATE.with(|s| {
        let s = s.borrow();
        (s.ui.upgrade(), s.generation)
    });
    let Some(ui) = ui else {
        return;
    };
    let ready = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.waiting || s.listeners.is_empty() {
            false
        } else {
            s.waiting = true;
            true
        }
    });
    if !ready {
        return;
    }
    let n = now();
    // A little past the boundary, so the time read then is the new one.
    let delay =
        model::until_next(n.second, millis(), settings().seconds) + Duration::from_millis(5);
    if let Err(e) = ui.after(delay, move || tick(generation)) {
        crate::log::error("clock", &e);
        STATE.with(|s| s.borrow_mut().waiting = false);
    }
}

/// The boundary came: everyone draws the clock again, then the next one
/// is waited for.
fn tick(generation: u64) {
    let current = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.generation != generation {
            return false;
        }
        s.waiting = false;
        true
    });
    if !current {
        return;
    }
    let c = settings();
    let parts = model::time_parts(&c, &now(), c.hour24(windows_h24()));
    let before = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().parts, parts.clone()));
    let turned = (c.face == Face::Flip && !before.is_empty() && before != parts).then_some(before);
    tell(turned.as_deref());
    arm();
}

/// Tells every listener; those that answer false are forgotten.
fn tell(turned: Option<&[String]>) {
    let listeners = STATE.with(|s| std::mem::take(&mut s.borrow_mut().listeners));
    let mut kept = Vec::new();
    for (id, f) in listeners {
        if f(turned) {
            kept.push((id, f));
        }
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        // Listeners added while they were told stay too.
        kept.append(&mut s.listeners);
        s.listeners = kept;
    });
}

/// The time changed under the clock (Windows' clock set, its zone, or
/// waking): it is read again at once.
pub fn time_changed() {
    STATE.with(|s| s.borrow_mut().parts = Vec::new());
    tell(None);
    restart();
}

/// Turns the flip cards whose figures changed from `from`, over a clock
/// drawn `size` big in `holder`.
pub fn turn(
    cx: &Rc<Context>,
    holder: &ContainerVisual,
    h: f32,
    outer_left: bool,
    from: &[String],
) -> Result<()> {
    let motion = Rc::clone(cx.ui.motion());
    if motion.reduced() {
        return Ok(());
    }
    let c = settings();
    let drawn = lay_on(cx, &c, &now(), h, outer_left);
    let arabic = crate::i18n::is_arabic();
    let mut flaps: Vec<Drawing> = Vec::new();
    let mut falls = Vec::new();
    let mut lands = Vec::new();
    for (i, card) in drawn.cards.iter().enumerate() {
        let Some(old) = from.get(i).map(|o| face::with_digits(o, c.digits)) else {
            continue;
        };
        if old == card.text {
            continue;
        }
        let half = (card.w, card.h / 2.0);
        let painter = |figures: String, which: Half| -> vanta_ui::surface::Paint {
            let (card, c, text) = (card.clone(), c.clone(), Rc::clone(&cx.text));
            let at = match which {
                Half::Top => (0.0, 0.0),
                Half::Bottom => (0.0, -card.h / 2.0),
            };
            Box::new(move |dc, _| {
                face::paint_card_half(dc, &card, &figures, Some(which), at, &c, &text, arabic)
            })
        };
        // The old bottom under the new one while it lands; the new bottom;
        // the old top over all, falling.
        let cover = Drawing::new(cx, holder, half, painter(old.clone(), Half::Bottom))?;
        let land = Drawing::new(cx, holder, half, painter(card.text.clone(), Half::Bottom))?;
        let fall = Drawing::new(cx, holder, half, painter(old, Half::Top))?;
        for (d, y) in [
            (&cover, card.y + half.1),
            (&land, card.y + half.1),
            (&fall, card.y),
        ] {
            d.visual().SetOffset(Vector3 {
                X: card.x,
                Y: y,
                Z: 0.0,
            })?;
        }
        fall.visual().SetCenterPoint(Vector3 {
            X: half.0 / 2.0,
            Y: half.1,
            Z: 0.0,
        })?;
        land.visual().SetCenterPoint(Vector3 {
            X: half.0 / 2.0,
            Y: 0.0,
            Z: 0.0,
        })?;
        land.visual().SetScale(Vector3 {
            X: 1.0,
            Y: 0.0,
            Z: 1.0,
        })?;
        falls.push(fall.visual().clone());
        lands.push(land.visual().clone());
        flaps.extend([cover, land, fall]);
    }
    if flaps.is_empty() {
        return Ok(());
    }
    let holder_kept = holder.clone();
    let m = Rc::clone(&motion);
    motion.batch(
        move || {
            // Falling gathers speed; landing slows to rest.
            let fall = m.keyframes(FALL, &[(0.0, 1.0), (0.6, 0.7), (1.0, 0.0)])?;
            let land = m.keyframes(LAND, &[(0.0, 0.0), (0.4, 0.7), (1.0, 1.0)])?;
            land.SetDelayTime(Duration::from_secs_f32(FALL).into())?;
            for v in &falls {
                v.StartAnimation(&windows::core::HSTRING::from("Scale.Y"), &fall)?;
            }
            for v in &lands {
                v.StartAnimation(&windows::core::HSTRING::from("Scale.Y"), &land)?;
            }
            Ok(())
        },
        move || {
            if let Ok(children) = holder_kept.Children() {
                for f in &flaps {
                    let _ = children.Remove(f.visual());
                }
            }
        },
    )
}

/// The clock laid out as `cx`'s surface shows it (tests, the editor's
/// preview).
pub fn drawn(cx: &Context, depth: f32, outer_left: bool) -> Drawn {
    lay_on(cx, &settings(), &now(), depth, outer_left)
}

/// Whether `WM_SETTINGCHANGE`'s `lparam` names the region's settings
/// ("intl"), where the time's format is.
pub fn regional(lparam: isize) -> bool {
    if lparam == 0 {
        return false;
    }
    // SAFETY: with this message a non-zero lparam is a NUL-terminated
    // string Windows keeps for the call.
    let what = unsafe { PCWSTR(lparam as *const u16).to_string() };
    what.is_ok_and(|w| w.eq_ignore_ascii_case("intl"))
}
