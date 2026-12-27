//! The Apps page's first section (`07` P1.6): the look of every app's
//! icon. A card for each of the six looks (Original, Dark, Light, Clear
//! glass, Smoked glass, Tinted) shows it on eight sample apps, drawn by the
//! icon pipeline ([`crate::icon_art::looks`]). Under the cards, Auto (a
//! switch: Dark while Windows is dark, Light while it is light, put on again
//! when Windows changes, [`follow_mode`]) and Tinted's colour (three
//! sliders). Choosing a card puts the look on every app at once
//! ([`crate::app_wear`]), on a thread, the last row saying how far it is;
//! Original gives every app its own icon back.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use vanta_core::app_look::{AppLook, Look, Tint};
use vanta_ui::layout::{Align, Grid, GridCell, Kind, Props, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::{radius, space, Theme, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::progress::ProgressBar;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::{Range, Widget};
use vanta_ui::Ui;
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::app_apply::Dirs;
use crate::app_list::Folders;
use crate::app_wear::Done;
use crate::i18n::{arabic, tr, trf, trn};
use crate::icon_art::{looks, Canvas};
use crate::lock_ext::LockSafe;

/// A sample app's picture in its card, the room between them and around
/// them on the desktop behind them, DIP: four to a row, the card's picture
/// fits a card at the window's least width.
const ICON: f32 = 28.0;
const ICON_GAP: f32 = space::SCALE[2];
const ICON_PAD: f32 = space::SCALE[2];
/// The cards, three to a row.
const CARDS_ACROSS: usize = 3;
/// The cards' looks, in order (Auto is the switch under them).
const CARDS: [Look; 6] = [
    Look::Original,
    Look::Dark,
    Look::Light,
    Look::Clear,
    Look::Smoked,
    Look::Tinted,
];
/// The progress bar's width in its row, DIP.
const BAR: f32 = 160.0;

/// What a look's card says under its name.
fn about(look: Look) -> &'static str {
    match look {
        Look::Original => "Each app's own icon",
        Look::Auto => {
            "Dark while Windows is dark, light while it is light. Shortcuts every user shares stay as they are when Windows changes: they need your permission."
        }
        Look::Dark => "Each symbol in its colour, on dark",
        Look::Light => "Each symbol in its colour, on light",
        Look::Clear => "A plain symbol on clear glass",
        Look::Smoked => "A plain symbol on smoked glass",
        Look::Tinted => "One colour for every icon",
    }
}

/// How far putting a look on is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Busy {
    /// Drawing the apps' icons: this many of this many.
    Drawing(usize, usize),
    /// Changing the shortcuts (Windows may ask for the rights).
    Applying,
}

/// The section as shown.
struct Shown {
    ui: Weak<Ui>,
    tiles: Vec<Tile>,
    /// Each card's picture, by look.
    pictures: Vec<Picture>,
    auto: Toggle,
    sliders: [Slider; 3],
    status: SettingRow,
    bar: Option<ProgressBar>,
    scale: f32,
    rtl: bool,
}

#[derive(Default)]
struct State {
    busy: Option<Busy>,
    /// Chosen while another was being put on: put on next.
    next: Option<AppLook>,
    /// What the last one did, since the window opened.
    last: Option<Done>,
    /// The cards' pictures.
    drawn: HashMap<Card, Rc<Pixels>>,
    /// Those a thread is to draw, or draws.
    drawing: HashSet<Card>,
    queue: Arc<Mutex<Queue>>,
    /// The colour of Tinted the sliders were moved to last.
    asked: Option<Card>,
    /// Where looks are put on in place of this PC (tests and the gate's
    /// pictures use only test shortcuts in a temporary folder, `07` P1).
    place: Option<(Dirs, Folders)>,
    /// Windows' mode in place of the real one (tests).
    dark: Option<bool>,
}

/// A card's picture: its look, a sample's side in pixels, from the right.
type Card = (String, u32, bool);

struct Wanted {
    key: Card,
    look: AppLook,
    dark: bool,
    at: looks::Sheet,
}

/// What the thread that draws the cards' pictures has to do; it ends when
/// nothing is left (the samples it draws from take 8 MB).
#[derive(Default)]
struct Queue {
    wanted: Vec<Wanted>,
    running: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
}

fn shown() -> Option<Rc<Shown>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// From now on looks are put on in `place` in place of this PC (none: this
/// PC's again).
pub fn use_place(place: Option<(Dirs, Folders)>) {
    STATE.with(|s| s.borrow_mut().place = place);
}

/// From now on Windows' mode is taken to be dark or light (none: as it is).
pub fn use_mode(dark: Option<bool>) {
    STATE.with(|s| s.borrow_mut().dark = dark);
}

/// Where looks are put on, when not on this PC.
pub(super) fn place() -> Option<(Dirs, Folders)> {
    STATE.with(|s| s.borrow().place.clone())
}

/// The cards, in the order of [`CARDS`] (tests).
pub fn tiles() -> Vec<Tile> {
    shown().map(|s| s.tiles.clone()).unwrap_or_default()
}

/// Tinted's sliders: hue, strength, brightness (tests).
pub fn sliders() -> Vec<Slider> {
    shown().map(|s| s.sliders.to_vec()).unwrap_or_default()
}

/// Whether a look is being put on (tests).
pub fn busy() -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        s.busy.is_some() || s.next.is_some()
    })
}

/// Whether a look is being put on now.
pub(super) fn putting_on() -> bool {
    STATE.with(|s| s.borrow().busy.is_some())
}

/// Whether every app that can wears the look saved: the last one put on
/// was it, and each app took it, everyone's shortcuts too.
fn on_all() -> bool {
    let took = STATE.with(|s| {
        let s = s.borrow();
        (s.last.as_ref()).is_none_or(|d| d.failed.is_empty() && d.shared_kept.is_empty())
    });
    took && saved().key(windows_dark()) == drawn()
}

/// The UI looks are put on from: the page's, or the one there is now that
/// its window closed.
fn ui_now() -> Option<Rc<Ui>> {
    shown().and_then(|s| s.ui.upgrade()).or_else(Ui::current)
}

/// The apps' editor put its batch on: a look chosen meanwhile goes on now.
pub(super) fn go_on() {
    let next = STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.busy.is_some() {
            None
        } else {
            s.next.take()
        }
    });
    if let (Some(look), Some(ui)) = (next, ui_now()) {
        start(&ui, look);
    }
}

/// The status row's title and caption (tests).
pub fn status() -> Option<(String, String)> {
    let (title, caption) = status_text();
    shown().map(|_| (title, caption))
}

/// The look last put on, named as its files are ([`AppLook::key`]).
fn drawn() -> Option<String> {
    vanta_core::paths::data_dir()
        .and_then(|dir| vanta_core::settings::load_settings(&dir).app_look_drawn)
}

/// The look as saved.
pub fn saved() -> AppLook {
    vanta_core::paths::data_dir().map_or_else(AppLook::default, |dir| {
        vanta_core::settings::load_settings(&dir).app_look.clamped()
    })
}

fn save(f: impl FnOnce(&mut AppLook)) {
    save_all(|s| {
        f(&mut s.app_look);
        s.app_look = s.app_look.clamped();
    });
}

/// `look` is the look for every app (an icon pack's, Restore all
/// originals'): put on with the apps' own choices ([`worn`]).
pub(super) fn keep(look: AppLook) {
    save(|l| *l = look);
}

/// `look` was put on every app with no choice of its own, Windows `dark`:
/// what that did.
pub(super) fn worn(look: AppLook, dark: bool, done: Done) {
    save_all(|s| s.app_look_drawn = look.key(dark));
    STATE.with(|s| s.borrow_mut().last = Some(done));
}

fn save_all(f: impl FnOnce(&mut vanta_core::settings::Settings)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    f(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("app looks", &e);
    }
}

/// Windows is dark: Auto is Dark (Windows' own mode, which its taskbar
/// follows, as the icons sit on the desktop and the taskbar).
fn windows_dark() -> bool {
    STATE
        .with(|s| s.borrow().dark)
        .unwrap_or_else(|| super::bar::system_theme() == Theme::Dark)
}

fn px(dip: f32, scale: f32) -> u32 {
    (dip * scale).round() as u32
}

/// Which picture `look`'s card shows, at `scale`, from the right when
/// `rtl`.
fn card(look: AppLook, dark: bool, scale: f32, rtl: bool) -> Card {
    (look.key(dark).unwrap_or_default(), px(ICON, scale), rtl)
}

/// How a card lays the sample apps out.
fn sheet(scale: f32, rtl: bool) -> looks::Sheet {
    looks::Sheet {
        side: px(ICON, scale),
        gap: px(ICON_GAP, scale),
        pad: px(ICON_PAD, scale),
        // Windows 11's own theme pictures are rounded so (02's least).
        radius: radius::XS * scale,
        rtl,
    }
}

/// Has a thread draw `look`'s card picture, shown in its card as it comes:
/// the page would wait most of a second for all of them, and a slider a
/// tenth for each step. Of Tinted's colours only the last asked for.
fn want(ui: &Rc<Ui>, look: AppLook, dark: bool, scale: f32, rtl: bool) {
    let Ok(poster) = ui.poster() else {
        return;
    };
    let key = card(look, dark, scale, rtl);
    let queue = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let queue = Arc::clone(&s.queue);
        let mut q = queue.lock_safe();
        if look.look == Look::Tinted {
            q.wanted.retain(|w| {
                let other = w.look.look != Look::Tinted;
                if !other {
                    s.drawing.remove(&w.key);
                }
                other
            });
        }
        if s.drawing.insert(key.clone()) {
            q.wanted.push(Wanted {
                key,
                look,
                dark,
                at: sheet(scale, rtl),
            });
        }
        let starts = !q.wanted.is_empty() && !std::mem::replace(&mut q.running, true);
        drop(q);
        starts.then_some(queue)
    });
    let Some(queue) = queue else {
        return;
    };
    let started = std::thread::Builder::new()
        .name("vanta-app-looks".into())
        .spawn(move || {
            let samples: Vec<Canvas> = (0..looks::SAMPLES.len())
                .filter_map(|i| looks::sample(i, 256))
                .collect();
            loop {
                let w = {
                    let mut q = queue.lock_safe();
                    if q.wanted.is_empty() {
                        q.running = false;
                        return;
                    }
                    q.wanted.remove(0)
                };
                let c = looks::sheet(&samples, w.look, w.dark, w.at);
                let pixels = Pixels {
                    width: c.width,
                    height: c.height,
                    bgra: c.to_bgra8_premultiplied(),
                };
                poster.post(move || came(w.key, pixels));
            }
        });
    if let Err(e) = started {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.drawing.clear();
            *s.queue.lock_safe() = Queue::default();
        });
        crate::log::error("app looks", &e);
    }
}

/// The picture `key`, which the thread drew: kept, and in its card if it
/// still shows that (Tinted's, each as it comes: the slider moves on).
fn came(key: Card, pixels: Pixels) {
    let pixels = Rc::new(pixels);
    let tinted = |key: &Card| key.0.starts_with("tinted");
    let kept = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.drawing.remove(&key);
        if tinted(&key) {
            // The slider went back meanwhile to the colour drawn before.
            let back = (s.asked.as_ref()).is_some_and(|a| *a != key && s.drawn.contains_key(a));
            if back {
                return false;
            }
            s.drawn.retain(|k, _| !tinted(k));
        }
        s.drawn.insert(key.clone(), Rc::clone(&pixels));
        true
    });
    if !kept {
        return;
    }
    let Some(s) = shown() else {
        return;
    };
    let (look, dark) = (saved(), windows_dark());
    for (&l, picture) in CARDS.iter().zip(&s.pictures) {
        let own = card(AppLook { look: l, ..look }, dark, s.scale, s.rtl);
        let moved = tinted(&own) && tinted(&key) && (own.1, own.2) == (key.1, key.2);
        if own == key || moved {
            if let Err(e) = picture.set_pixels(Some(Rc::clone(&pixels))) {
                crate::log::error("app looks", &e);
            }
        }
    }
}

/// The looks whose pictures are drawn, named as their files are; empty for
/// the apps' own icons (tests).
pub fn drawn_looks() -> Vec<String> {
    let mut all: Vec<String> =
        STATE.with(|s| s.borrow().drawn.keys().map(|k| k.0.clone()).collect());
    all.sort();
    all
}

/// Whether a card's picture is still to come (tests, the gate's pictures).
pub fn drawing() -> bool {
    STATE.with(|s| !s.borrow().drawing.is_empty())
}

/// The status row's words now.
fn status_text() -> (String, String) {
    let look = saved().look;
    let missed = super::apps_editor::missed();
    STATE.with(|s| {
        let s = s.borrow();
        status_of(s.busy, s.last.as_ref(), look, missed)
    })
}

/// The status row's words while `busy` or after `last`, `look` chosen.
/// `missed`: how many apps could not take a look of their own, which
/// nothing else says.
fn status_of(
    busy: Option<Busy>,
    last: Option<&Done>,
    look: Look,
    missed: usize,
) -> (String, String) {
    let own = (missed > 0).then(|| {
        trn(
            "{} apps could not take the look chosen for them",
            missed as u64,
            &[&missed],
        )
    });
    let everywhere = || tr("On the desktop, in Start and on the taskbar").to_owned();
    match (busy, last) {
        (Some(Busy::Drawing(_, 0)), _) => (
            tr("Drawing the icons").to_owned(),
            tr("Looking for your apps…").to_owned(),
        ),
        (Some(Busy::Drawing(i, n)), _) => (
            tr("Drawing the icons").to_owned(),
            trn("{} of {} apps", n as u64, &[&i, &n]),
        ),
        (Some(Busy::Applying), _) => (
            tr("Changing the shortcuts").to_owned(),
            tr("Windows may ask for the rights to change everyone's").to_owned(),
        ),
        (None, Some(d)) if look == Look::Original && !d.failed.is_empty() => (
            tr("Not every icon went back").to_owned(),
            own.unwrap_or_else(|| tr("Choose Original again to try once more.").to_owned()),
        ),
        (None, _) if look == Look::Original => (
            tr("Every app shows its own icon").to_owned(),
            own.unwrap_or_else(everywhere),
        ),
        (None, Some(d)) => {
            let mut words: Vec<String> = own.into_iter().collect();
            let (failed, shared) = (d.failed.len(), d.shared_kept.len());
            if failed > 0 {
                words.push(trn("{} apps could not take it", failed as u64, &[&failed]));
            }
            if words.is_empty() && shared == 0 {
                words.push(everywhere());
            }
            if d.skipped > 0 {
                words.push(trf("Apps with no shortcut to change: {}", &[&d.skipped]));
            }
            // With the way to have them changed: chosen again, Windows
            // asks for the rights.
            if shared > 0 && look == Look::Auto {
                words.push(trf(
                    "Apps whose shortcuts for every user did not change: {}. Turn Follow Windows off and on again to change them.",
                    &[&shared],
                ));
            } else if shared > 0 {
                words.push(trf(
                    "Apps whose shortcuts for every user did not change: {}. Choose the look again to change them.",
                    &[&shared],
                ));
            }
            (
                trn("{} apps show the look", d.changed as u64, &[&d.changed]),
                words.join(" · "),
            )
        }
        // Put on before VANTA started: how many took it is not known now.
        (None, None) => (
            tr("Your apps show the look").to_owned(),
            own.unwrap_or_else(everywhere),
        ),
    }
}

/// Builds the section at the top of the page's groups.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let look = saved();
    let dark = windows_dark();
    let rtl = cx.direction == vanta_ui::layout::Direction::Rtl;
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let title = Label::new(&cx, b.tree(), tr("Icon look"), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, title.node());
    b.still(title);
    let words = Label::new(
        &cx,
        b.tree(),
        tr("One look for every app's icon on the desktop, in Start and on the taskbar."),
        Style::BODY,
        TEXT_SECONDARY,
    );
    b.tree().append(column, words.node());
    b.still(words);

    let grid = b.tree().add(
        Kind::Grid(
            Grid::new(vec![Track::Flex(1.0); CARDS_ACROSS]).gaps(space::CARD_GAP, space::CARD_GAP),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, grid);
    let mut tiles = Vec::new();
    let mut all_pictures = Vec::new();
    let (wide, high) = looks::size(looks::SAMPLES.len() as u32, sheet(cx.scale, rtl));
    let mut to_draw = Vec::new();
    for (i, l) in CARDS.into_iter().enumerate() {
        let name = tr(l.name());
        let tile = Tile::new(&cx, b.tree(), name, space::SCALE[3])?.describe(tr(about(l)));
        let props = b.tree().props(tile.node());
        b.tree().set_props(
            tile.node(),
            Props {
                cell: GridCell::at(i / CARDS_ACROSS, i % CARDS_ACROSS),
                align: Some((Align::Stretch, Align::Stretch)),
                ..props
            },
        );
        b.tree().append(grid, tile.node());
        b.live(tile.clone());
        let own = AppLook { look: l, ..look };
        let key = card(own, dark, cx.scale, rtl);
        let pixels = STATE.with(|s| s.borrow().drawn.get(&key).cloned());
        if pixels.is_none() {
            to_draw.push(own);
        }
        let shown = Picture::sized(
            &cx,
            b.tree(),
            wide as f32 / cx.scale,
            high as f32 / cx.scale,
        );
        // Its own size, at the card's leading edge, as the words under it.
        b.tree()
            .set_props(shown.node(), Props::aligned(Align::Start, Align::Start));
        b.tree().append(tile.content(), shown.node());
        shown.set_pixels(pixels)?;
        b.live(shown.clone());
        all_pictures.push(shown);
        let text = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[0])),
            Props::aligned(Align::Stretch, Align::Start),
        );
        b.tree().append(tile.content(), text);
        let label = Label::new(&cx, b.tree(), name, Style::BODY_STRONG, TEXT_PRIMARY);
        b.tree().append(text, label.node());
        b.still(label);
        let line = Label::new(&cx, b.tree(), tr(about(l)), Style::CAPTION, TEXT_SECONDARY);
        b.tree().append(text, line.node());
        b.still(line);
        tile.set_chosen(look.look.resolved(dark) == l)?;
        tile.on_invoke(move || later(move || choose(l)));
        tiles.push(tile);
    }

    // Tinted's colour.
    let tinted = look.look == Look::Tinted;
    let slider = |b: &mut Builder, name: &str, max: f64, value: f64, shown: fn(f64) -> String| {
        let s = Slider::new(
            &cx,
            b.tree(),
            tr(name),
            Range {
                min: 0.0,
                max,
                value,
                step: 1.0,
            },
        )?
        .format(shown);
        s.set_enabled(tinted)?;
        Ok::<_, windows::core::Error>(s)
    };
    let hue = slider(b, "Hue", 359.0, f64::from(look.tint.hue.round()), degrees)?;
    let strength = slider(
        b,
        "Strength",
        100.0,
        f64::from((look.tint.strength * 100.0).round()),
        super::overview::percent,
    )?;
    let brightness = slider(
        b,
        "Brightness",
        100.0,
        f64::from((look.tint.brightness * 100.0).round()),
        super::overview::percent,
    )?;
    let set_tint = |f: fn(&mut Tint, f32)| {
        move |v: f64| {
            let mut t = saved().tint;
            f(&mut t, v as f32);
            tint_moved(t, false);
        }
    };
    let settle_tint = |f: fn(&mut Tint, f32)| {
        move |v: f64| {
            let mut t = saved().tint;
            f(&mut t, v as f32);
            tint_moved(t, true);
        }
    };
    hue.on_change(set_tint(|t, v| t.hue = v));
    hue.on_settle(settle_tint(|t, v| t.hue = v));
    strength.on_change(set_tint(|t, v| t.strength = v / 100.0));
    strength.on_settle(settle_tint(|t, v| t.strength = v / 100.0));
    brightness.on_change(set_tint(|t, v| t.brightness = v / 100.0));
    brightness.on_settle(settle_tint(|t, v| t.brightness = v / 100.0));
    let auto = Toggle::new(&cx, b.tree(), "")?.on(look.look == Look::Auto);
    auto.on_change(|on| later(move || follow(on)));
    let auto_row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr("Follow Windows"),
        Some(tr(about(Look::Auto))),
        Trailing::Toggle(auto.clone()),
    )?
    .wrap(b.tree());
    let mut spots = vec![
        ("Icon look", grid, grid),
        ("Follow Windows", auto_row.node(), auto.node()),
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Follow Windows"), vec![auto_row])?;
    b.tree().append(column, group.node());
    b.live(group);

    // Tinted's colour, under its name as the apps' groups below.
    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[2])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(column, holder);
    let name = Label::new(
        &cx,
        b.tree(),
        tr("Tinted"),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    )
    .heading();
    b.tree().append(holder, name.node());
    b.still(name);
    let mut rows = Vec::new();
    for (name, caption, s) in [
        ("Hue", "The colour of every icon", &hue),
        ("Strength", "How much of the colour shows", &strength),
        ("Brightness", "How light the symbols are", &brightness),
    ] {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(name),
            Some(tr(caption)),
            Trailing::Control(s.node()),
        )?;
        spots.push((name, row.node(), s.node()));
        rows.push(row);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr("Tinted"), rows)?;
    b.tree().append(holder, group.node());
    b.live(group);
    for s in [&hue, &strength, &brightness] {
        b.live(s.clone());
    }

    // How far putting the look on is.
    let (title, caption) = status_text();
    let bar = match STATE.with(|s| s.borrow().busy) {
        Some(busy) => {
            let value = match busy {
                Busy::Drawing(i, n) if n > 0 => Some(i as f64 / n as f64),
                _ => None,
            };
            Some(ProgressBar::new(&cx, b.tree(), &title, value)?.width(b.tree(), BAR))
        }
        None => None,
    };
    let status = SettingRow::new(
        &cx,
        b.tree(),
        None,
        &title,
        Some(&caption),
        bar.as_ref()
            .map_or(Trailing::Nothing, |p| Trailing::Control(p.node())),
    )?
    .wrap(b.tree());
    let group = SettingGroup::new(&cx, b.tree(), tr("Where it shows"), vec![status.clone()])?;
    b.tree().append(column, group.node());
    b.live(group);
    if let Some(p) = &bar {
        b.live(p.clone());
    }
    for (name, row, control) in spots {
        index.add(
            name,
            arabic(name),
            ("Apps", arabic("Apps")),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }
    let me = Rc::new(Shown {
        ui: Rc::downgrade(&cx.ui),
        tiles,
        pictures: all_pictures,
        scale: cx.scale,
        rtl,
        auto,
        sliders: [hue, strength, brightness],
        status,
        bar,
    });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&me));
    for look in to_draw {
        want(&cx.ui, look, dark, cx.scale, rtl);
    }
    b.keep(me);
    Ok(())
}

/// A hue, in degrees.
pub(super) fn degrees(v: f64) -> String {
    trf("{}°", &[&v.round()])
}

/// Runs `f` once what runs now is done.
fn later(f: impl FnOnce() + 'static) {
    let Some(ui) = shown().and_then(|s| s.ui.upgrade()) else {
        return;
    };
    if let Err(e) = ui.after(Duration::ZERO, f) {
        crate::log::error("app looks", &e);
    }
}

/// The card `look` was chosen (Auto off), or Auto (`follow`): it is saved
/// and put on every app.
fn choose(look: Look) {
    if saved().look == look && !busy() && on_all() {
        return;
    }
    save(|l| l.look = look);
    let dark = windows_dark();
    if let Some(s) = shown() {
        for (tile, l) in s.tiles.iter().zip(CARDS) {
            let _ = tile.set_chosen(l == look.resolved(dark));
        }
        let _ = s.auto.set_on(look == Look::Auto);
        for slider in &s.sliders {
            let _ = slider.set_enabled(look == Look::Tinted);
        }
        if let Some(ui) = s.ui.upgrade() {
            start(&ui, saved());
        }
    }
}

/// Auto turned on or off. Off, the look Auto draws now stays.
fn follow(on: bool) {
    let now = saved().look;
    if on {
        choose(Look::Auto);
    } else if now == Look::Auto {
        choose(now.resolved(windows_dark()));
    }
}

/// Tinted's colour moved: its card drawn again; once it rests, saved and,
/// when Tinted is worn, put on.
fn tint_moved(tint: Tint, settled: bool) {
    let look = AppLook {
        look: Look::Tinted,
        tint,
    };
    if let Some(s) = shown() {
        let at = CARDS.iter().position(|l| *l == Look::Tinted);
        if let (Some(picture), Some(ui)) = (at.and_then(|i| s.pictures.get(i)), s.ui.upgrade()) {
            let dark = windows_dark();
            let key = card(look, dark, s.scale, s.rtl);
            let drawn = STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.asked = Some(key.clone());
                s.drawn.get(&key).cloned()
            });
            match drawn {
                Some(drawn) => {
                    let _ = picture.set_pixels(Some(drawn));
                }
                None => want(&ui, look, dark, s.scale, s.rtl),
            }
        }
    }
    if !settled {
        return;
    }
    save(|l| l.tint = tint);
    let now = saved();
    if now.look == Look::Tinted {
        if let Some(ui) = shown().and_then(|s| s.ui.upgrade()) {
            start(&ui, now);
        }
    }
}

/// Puts `look` on every app on a thread; one chosen meanwhile waits for
/// it. `asked`: the person chose it (Windows may ask for the rights to
/// change everyone's shortcuts); Auto following Windows asks for none,
/// and everyone's shortcuts keep the look they had.
fn start_with(ui: &Rc<Ui>, look: AppLook, asked: bool) {
    // Never two at once on the same shortcuts: the apps' editor's batch
    // first (`go_on`).
    if putting_on() || super::apps_editor::putting_on() {
        STATE.with(|s| s.borrow_mut().next = Some(look));
        return;
    }
    let place = STATE.with(|s| s.borrow().place.clone());
    // While the page shows test shortcuts, a look goes on them or nowhere:
    // never on this PC's (`07` P1).
    if place.is_none() && super::apps::reads_test_folders() {
        crate::log::error("app looks", &"test shortcuts shown, no test place");
        return;
    }
    let Ok(poster) = ui.poster() else {
        return;
    };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = Some(Busy::Drawing(0, 0));
        s.next = None;
    });
    super::apps::rebuild();
    let dark = windows_dark();
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vanta.exe"));
    let progress_poster = ui.poster().ok();
    let started = std::thread::Builder::new()
        .name("vanta-app-looks".into())
        .spawn(move || {
            let _com = crate::desktop_icons::Com::new();
            let test = place.is_some();
            let (dirs, folders) = match place {
                Some(p) => p,
                None => match crate::app_apply::Dirs::this_pc() {
                    Some(d) => (d, Folders::this_pc()),
                    None => {
                        poster.post(move || finish(look, dark, Done::default()));
                        return;
                    }
                },
            };
            let apps = crate::app_list::scan(&folders);
            let heard = move |i: usize, n: usize| {
                if let Some(p) = &progress_poster {
                    p.post(move || progress(Busy::Drawing(i, n)));
                }
            };
            let done = if test || !asked {
                let mut sys = vanta_core::ledger::windows::Windows;
                crate::app_wear::wear(&mut sys, &dirs, &folders, &apps, look, dark, &heard)
            } else {
                let mut sys = crate::elevated::AppSystem::new(&exe, &dirs.data);
                crate::app_wear::wear(&mut sys, &dirs, &folders, &apps, look, dark, &heard)
            };
            poster.post(move || finish(look, dark, done));
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = None);
        crate::log::error("app looks", &e);
    }
}

fn start(ui: &Rc<Ui>, look: AppLook) {
    start_with(ui, look, true);
}

/// Shows how far putting the look on is.
fn progress(busy: Busy) {
    let busy = match busy {
        Busy::Drawing(i, n) if i >= n && n > 0 => Busy::Applying,
        b => b,
    };
    STATE.with(|s| s.borrow_mut().busy = Some(busy));
    if let Some(s) = shown() {
        let (title, caption) = status_text();
        let _ = s.status.set_text(&title, Some(&caption));
        if let Some(bar) = &s.bar {
            let _ = bar.set_value(match busy {
                Busy::Drawing(i, n) if n > 0 => Some(i as f64 / n as f64),
                _ => None,
            });
        }
    }
}

/// Putting `look` on is done: what was drawn is saved, the next look
/// waiting is put on, else the apps are read again, and Windows' mode when
/// it changed meanwhile.
fn finish(look: AppLook, dark: bool, done: Done) {
    let names: Vec<String> = (done.failed.iter().chain(&done.shared_kept))
        .map(|(name, why)| format!("{name}: {why}"))
        .collect();
    if !names.is_empty() {
        crate::log::error("app looks", &names.join("; "));
    }
    save_all(|s| s.app_look_drawn = look.key(dark));
    let next = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.busy = None;
        s.last = Some(done);
        s.next.take()
    });
    match (next, ui_now()) {
        (Some(n), Some(ui)) => start(&ui, n),
        _ => {
            super::apps_editor::go_on();
            super::changed::elsewhere();
            super::apps::read_again();
            super::apps::rebuild();
            if let Some(ui) = ui_now() {
                follow_mode(&ui);
            }
        }
    }
}

/// Windows' mode may have changed: the look worn is put on as Windows' mode
/// now has it, when that is not what was put on last.
pub fn follow_mode(ui: &Rc<Ui>) {
    let look = saved();
    if !look.look.follows_windows() || busy() {
        return;
    }
    if look.key(windows_dark()) != drawn() {
        start_with(ui, look, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `n` apps, each with why.
    fn apps(n: usize) -> Vec<(String, String)> {
        vec![("Notepad".to_owned(), "declined".to_owned()); n]
    }

    #[test]
    fn originals_that_did_not_all_go_back_are_told() {
        let of = |last: Option<&Done>, look| status_of(None, last, look, 0).0;
        assert_eq!(of(None, Look::Original), "Every app shows its own icon");
        assert_eq!(
            of(Some(&Done::default()), Look::Original),
            "Every app shows its own icon"
        );
        let failed = Done {
            changed: 3,
            failed: apps(1),
            ..Done::default()
        };
        assert_eq!(
            of(Some(&failed), Look::Original),
            "Not every icon went back"
        );
        assert_eq!(of(Some(&failed), Look::Dark), "3 apps show the look");
    }

    #[test]
    fn everyones_shortcuts_left_as_they_were_are_told_with_the_way_to_change_them() {
        let done = Done {
            changed: 3,
            shared_kept: apps(4),
            ..Done::default()
        };
        let of = |look| status_of(None, Some(&done), look, 0);
        assert_eq!(
            of(Look::Dark),
            (
                "3 apps show the look".to_owned(),
                "Apps whose shortcuts for every user did not change: 4. Choose the look again to change them."
                    .to_owned()
            )
        );
        // Following Windows, VANTA asks for no rights: the switch does.
        assert_eq!(
            of(Look::Auto).1,
            "Apps whose shortcuts for every user did not change: 4. Turn Follow Windows off and on again to change them."
        );
    }

    #[test]
    fn apps_with_no_shortcut_are_counted_under_the_look() {
        let mut done = Done {
            changed: 3,
            skipped: 2,
            ..Done::default()
        };
        let of = |done: &Done, missed| status_of(None, Some(done), Look::Dark, missed).1;
        assert_eq!(
            of(&done, 0),
            "On the desktop, in Start and on the taskbar · Apps with no shortcut to change: 2"
        );
        assert_eq!(
            of(&done, 1),
            "1 app could not take the look chosen for it · Apps with no shortcut to change: 2"
        );
        done.failed = apps(1);
        assert_eq!(
            of(&done, 0),
            "1 app could not take it · Apps with no shortcut to change: 2"
        );
    }
}
