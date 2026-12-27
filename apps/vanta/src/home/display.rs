//! The Screen light and colour page (`07` P4): each screen with what the
//! PC can set on it (its own brightness and contrast over DDC/CI, Windows'
//! brightness on a built-in screen, or only the colour curve), its HDR,
//! a quick check (three tests) and a full calibration
//! ([`super::calibrate`]), and its last calibration: the day, the profile
//! kept, Before and After (which switch the whole screen) and Undo. What the
//! screen or the graphics card said no to is told over its card.
//!
//! The screens are read on a thread of their own (asking each over DDC/CI
//! takes a moment) and again once a calibration closes or Windows says that
//! they changed ([`follow`]); the page is built again with what was read.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind as LayoutKind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::RING_SMALL;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::progress::{Spin, Spinner};
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::Widget;
use vanta_ui::Ui;
use windows::core::Result;

use super::options::Index;
use super::page::Frame;
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::calibration::Kind;
use crate::calibration_device::{self as device, Screen};
use crate::i18n::{arabic, tr, trf};

/// The page, as the window's index names it.
const PAGE: &str = "Screen light and colour";

#[derive(Default)]
struct State {
    /// The screens as last read; none until the first read is done.
    screens: Option<Vec<Screen>>,
    busy: bool,
    /// They changed while they were read: once more after it.
    again: bool,
    ui: Weak<Ui>,
    rebuild: Option<Rc<dyn Fn()>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The settings window gives what builds it again.
pub fn on_rebuild(f: impl Fn() + 'static) {
    STATE.with(|s| s.borrow_mut().rebuild = Some(Rc::new(f)));
}

fn rebuild() {
    let hook = STATE.with(|s| s.borrow().rebuild.clone());
    if let Some(f) = hook {
        f();
    }
}

/// Forgets the screens read, so that the next build reads them again
/// (tests, and a calibration closed).
pub fn forget() {
    STATE.with(|s| s.borrow_mut().screens = None);
}

/// The screens as the page has them (tests).
pub fn screens() -> Option<Vec<Screen>> {
    STATE.with(|s| s.borrow().screens.clone())
}

/// Windows' screens may be others (one more, one less, HDR turned on):
/// those that were read are read again.
pub fn follow() {
    // Read again as it closes, at once when its screen is another now;
    // until then the wizard has the screen.
    if super::calibrate::is_open() {
        super::calibrate::follow();
        return;
    }
    let ui = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.again = s.busy;
        if s.ui.upgrade().is_none() {
            s.screens = None;
        }
        (s.screens.is_some() && !s.busy).then(|| s.ui.clone())
    });
    if let Some(ui) = ui {
        read(&ui);
    }
}

/// A screen took a value again, or it or the graphics card said no to one:
/// the wizard says so, or the page with the levels there are now.
fn refused() {
    if super::calibrate::is_open() {
        super::calibrate::refused();
        return;
    }
    // While they are read for the first time it is built after that.
    if STATE.with(|s| s.borrow().screens.is_some()) {
        rebuild();
    }
    follow();
}

/// Reads the screens on a thread, then builds the page again when they are
/// others.
fn read(ui: &Weak<Ui>) {
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    if STATE.with(|s| std::mem::replace(&mut s.borrow_mut().busy, true)) {
        return;
    }
    let done = move |list: Vec<Screen>| {
        device::take_back_strays(&list);
        let (news, again) = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let news = s.screens.as_ref() != Some(&list);
            s.screens = Some(list);
            s.busy = false;
            (news, std::mem::take(&mut s.again))
        });
        if news {
            rebuild();
        }
        if again {
            follow();
        }
    };
    if device::with_fake(|_| ()).is_some() {
        // Tests: the fake screens, at once.
        let list = device::screens();
        poster.post(move || done(list));
        return;
    }
    let started = std::thread::Builder::new()
        .name("vanta-screens".into())
        .spawn(move || {
            let list = device::screens();
            poster.post(move || done(list));
        });
    if let Err(e) = started {
        STATE.with(|s| s.borrow_mut().busy = false);
        crate::log::error("display", &e);
    }
}

pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let Some(page) = pages::index_of(PAGE) else {
            return Ok(());
        };
        match frames.get(page) {
            Some(frame) => build(b, frame, page, index),
            None => Ok(()),
        }
    })
}

/// What the PC can set on `screen`, in a few words.
pub fn can_set(screen: &Screen) -> &'static str {
    let can = &screen.can;
    match (
        can.brightness.is_some(),
        can.contrast.is_some(),
        can.panel.is_some(),
    ) {
        (true, true, _) => "Its brightness and contrast over DDC/CI, and the colour curve",
        (true, false, _) => "Its brightness over DDC/CI, and the colour curve",
        (false, _, true) => "Windows' brightness, and the colour curve",
        _ => "Only the colour curve: it doesn't answer DDC/CI",
    }
}

/// Where the screen at `rect` stands from the main one at `main`: beside it
/// before over or under it.
fn side(rect: [i32; 4], main: [i32; 4]) -> &'static str {
    if rect[2] <= main[0] {
        "{} (left of the main screen)"
    } else if rect[0] >= main[2] {
        "{} (right of the main screen)"
    } else if rect[1] < main[1] {
        "{} (above the main screen)"
    } else {
        "{} (below the main screen)"
    }
}

/// What each of `screens` is called: its name. Of those that share one, each
/// says where it stands from the main screen too, and is counted when that
/// is not enough.
fn names(screens: &[Screen]) -> Vec<String> {
    let main = screens.iter().find(|s| s.primary).map(|s| s.rect);
    let mut names: Vec<String> = Vec::new();
    for screen in screens {
        let shared = screens.iter().filter(|s| s.name == screen.name).count() > 1;
        let name = match main {
            Some(_) if shared && screen.primary => trf("{} (main screen)", &[&screen.name]),
            Some(main) if shared => trf(side(screen.rect, main), &[&screen.name]),
            _ => screen.name.clone(),
        };
        let counted = (2..).map(|n| format!("{name} {n}"));
        let free = std::iter::once(name.clone())
            .chain(counted)
            .find(|n| !names.contains(n));
        names.push(free.unwrap_or(name));
    }
    names
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let ui = Rc::downgrade(&cx.ui);
    STATE.with(|s| s.borrow_mut().ui = ui.clone());
    super::calibrate::on_closed(|| {
        forget();
        let ui = STATE.with(|s| s.borrow().ui.clone());
        read(&ui);
    });
    let poster = cx.ui.poster()?;
    device::on_refused(move || {
        poster.post(refused);
    });
    let column = b.tree().add(
        LayoutKind::Stack(Stack::column().gap(space::SCALE[6])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    let Some(screens) = STATE.with(|s| s.borrow().screens.clone()) else {
        read(&ui);
        let spinner = Spinner::new(
            &cx,
            b.tree(),
            tr("Reading your screens…"),
            Spin::Arcs,
            RING_SMALL,
        )?;
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("Reading your screens…"),
            None,
            Trailing::Control(spinner.node()),
        )?;
        spinner.start()?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Screens"), vec![row])?;
        b.tree().append(column, group.node());
        b.live(group);
        b.live(spinner);
        return Ok(());
    };
    let outcomes = crate::screen_results::load();
    let called = names(&screens);
    for (n, (screen, called)) in screens.iter().zip(&called).enumerate() {
        let mut rows = Vec::new();

        // What the PC can set, and HDR on.
        rows.push(SettingRow::new(
            &cx,
            b.tree(),
            Some(Icon::Monitor),
            tr("What the PC can set"),
            Some(tr(can_set(screen))),
            Trailing::Nothing,
        )?);
        if screen.can.hdr {
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                Some(Icon::Sun),
                tr("HDR is on"),
                Some(tr("The HDR tests, kept in an HDR profile")),
                Trailing::Nothing,
            )?);
        }

        // The two calibrations.
        for (kind, title, caption, icon) in [
            (
                Kind::Quick,
                "Quick check",
                if screen.can.hdr {
                    "Three HDR tests, about a minute"
                } else {
                    "Three tests, about a minute"
                },
                Icon::Gauge,
            ),
            (
                Kind::Full,
                "Full calibration",
                if screen.can.hdr {
                    "Every HDR test, about five minutes"
                } else {
                    "Every test, about five minutes"
                },
                Icon::Palette,
            ),
        ] {
            let start = Button::new(&cx, b.tree(), tr("Begin"), Variant::Secondary)?
                .describe(tr(caption))
                .named(&trf("{}: {}", &[&tr(title), called]));
            let go = {
                let (screen, called) = (screen.clone(), called.clone());
                move || {
                    let opened = super::calibrate::open(screen.clone(), called.clone(), kind);
                    if let Err(e) = opened {
                        crate::log::error("display", &e);
                    }
                }
            };
            start.on_invoke(go.clone());
            let node = start.node();
            let row = SettingRow::new(
                &cx,
                b.tree(),
                Some(icon),
                tr(title),
                Some(tr(caption)),
                Trailing::Control(node),
            )?;
            row.on_invoke(go);
            if n == 0 {
                index.add(
                    title,
                    arabic(title),
                    (PAGE, arabic(PAGE)),
                    Spot {
                        page,
                        row: row.node(),
                        scroll: Some(frame.scroll().clone()),
                        control: Some(node),
                    },
                );
            }
            rows.push(row);
            b.live(start);
        }

        // HDR the screen has, turned off: Windows' own switch.
        if screen.hdr.is_some_and(|h| h.supported && !h.on) {
            let open = Button::new(&cx, b.tree(), tr("Display settings"), Variant::Secondary)?
                .describe(tr("Turn it on in Windows to calibrate HDR"));
            let settings = || crate::report::open("ms-settings:display");
            open.on_invoke(settings);
            let row = SettingRow::new(
                &cx,
                b.tree(),
                Some(Icon::Sun),
                tr("HDR is off"),
                Some(tr("Turn it on in Windows to calibrate HDR")),
                Trailing::Control(open.node()),
            )?;
            row.on_invoke(settings);
            rows.push(row);
            b.live(open);
        }

        // The last calibration.
        if let Some(o) = outcomes.get(&screen.id) {
            let now = device::setting(screen, &device::values(screen));
            let trailing = b.tree().add(
                LayoutKind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
                Props::default(),
            );
            if let Some(after) = crate::screen_results::showing(o, &now) {
                let compare = Segmented::new(
                    &cx,
                    b.tree(),
                    &trf("Compare: {}", &[called]),
                    &[tr("Before"), tr("After")],
                    usize::from(after),
                )?;
                let (screen, outcome) = (screen.clone(), o.clone());
                compare.on_change(move |i| device::show_outcome(&screen, &outcome, i == 1));
                b.tree().append(trailing, compare.node());
                b.live(compare);
            }
            let undo = Button::new(&cx, b.tree(), tr("Undo"), Variant::Secondary)?
                .icon(Icon::RotateCcw)
                .named(&trf("Undo: {}", &[called]));
            {
                let (screen, before) = (screen.clone(), o.before);
                undo.on_invoke(move || {
                    let now = device::values(&screen);
                    let start = device::values_of(&screen.can, &before);
                    device::undo(&screen, &now, &start);
                    forget();
                    let ui = STATE.with(|s| s.borrow().ui.clone());
                    read(&ui);
                });
            }
            b.tree().append(trailing, undo.node());
            b.live(undo);
            let caption = if o.profile.is_empty() {
                o.date.clone()
            } else {
                trf("{}, profile {}", &[&o.date, &o.profile])
            };
            rows.push(SettingRow::new(
                &cx,
                b.tree(),
                Some(Icon::CircleCheck),
                tr("Last calibration"),
                Some(&caption),
                Trailing::Control(trailing),
            )?);
        }

        let name = if screen.primary {
            trf("{} (main screen)", &[&screen.name])
        } else {
            called.clone()
        };
        // Its name over its card, as the General page's groups.
        let holder = b.tree().add(
            LayoutKind::Stack(Stack::column().gap(space::SCALE[3])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(column, holder);
        let title = Label::new(&cx, b.tree(), name.clone(), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(holder, title.node());
        b.still(title);
        let refused: Vec<String> = device::refused(screen)
            .into_iter()
            .map(super::calibrate::refused_text)
            .collect();
        if !refused.is_empty() {
            let banner = Banner::new(&cx, b.tree(), Tone::Warn, &refused.join(" "), None)?;
            b.tree().append(holder, banner.node());
            b.still(banner);
        }
        let group = SettingGroup::new(&cx, b.tree(), &name, rows)?;
        b.tree().append(holder, group.node());
        b.live(group);
    }
    if screens.is_empty() {
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr("No screen answered"),
            Some(tr("Windows didn't list a screen to calibrate.")),
            Trailing::Nothing,
        )?;
        let group = SettingGroup::new(&cx, b.tree(), tr("Screens"), vec![row])?;
        b.tree().append(column, group.node());
        b.live(group);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::Can;

    /// Two screens of one model had the same name over their cards, on their
    /// buttons and in the wizard.
    #[test]
    fn screens_of_one_name_say_where_they_stand() {
        crate::i18n::set_language("en");
        let screen = |n: usize, name: &str, x: i32, y: i32| {
            device::fake_screen(n, name, [x, y, x + 1920, y + 1080], Can::default())
        };
        let mut all = vec![
            screen(0, "Studio", 0, 0),
            screen(1, "Studio", -1920, 200),
            screen(2, "Projector", 1920, -300),
        ];
        assert_eq!(
            names(&all),
            [
                "Studio (main screen)",
                "Studio (left of the main screen)",
                "Projector",
            ]
        );
        // One on each side, over and under, and two on the same side.
        all[2].name = "Studio".into();
        all.push(screen(3, "Studio", 100, -1080));
        all.push(screen(4, "Studio", -100, 1080));
        all.push(screen(5, "Studio", 3840, 0));
        assert_eq!(
            names(&all)[2..],
            [
                "Studio (right of the main screen)",
                "Studio (above the main screen)",
                "Studio (below the main screen)",
                "Studio (right of the main screen) 2",
            ]
        );
        // One alone needs only its name.
        assert_eq!(names(&all[..1]), ["Studio"]);
        // Windows named no main one: counted.
        assert_eq!(names(&all[1..3]), ["Studio", "Studio 2"]);
    }
}
