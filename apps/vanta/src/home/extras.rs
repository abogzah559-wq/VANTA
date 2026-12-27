//! The Tweaks page's handy extras (`07` P2; 0.1.0's "Handy extras" and
//! "Windows that stick"): what VANTA does itself while it runs, writing
//! nothing of Windows' that stays. Each follows its setting at once:
//!
//! - the wheel over the taskbar moves the volume, and a middle click on an
//!   app there closes its window: over Windows' taskbar through the mouse
//!   hook ([`super::mouse`]), over the VANTA bar by the bar itself
//!   ([`super::bar_apps`]);
//! - Windows' taskbar hides only while a window fills its screen
//!   ([`crate::taskbar_extras`]); with the VANTA bar in its place this
//!   waits (`07` P0's table);
//! - Alt + drag moves a window, Ctrl + Shift + wheel makes it see-through
//!   ([`super::mouse`], [`crate::tweaks`]);
//! - a window dragged or resized sticks to the edges it comes near
//!   ([`crate::window_snap`]).
//!
//! And the shortcut that keeps the window in front on top (`07` P5).

use std::rc::Rc;
use std::sync::Mutex;

use vanta_core::conflicts::Feature;
use vanta_core::settings::Settings;
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::ui::Ui;
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::toast::Message;
use vanta_ui::widgets::Widget;
use windows::core::Result as WinResult;

use super::mouse::{self, Wants};
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};
use crate::lock_ext::LockSafe;
use crate::window_snap::{self, Mode, Saved};

/// The number the keep-on-top shortcut is held with.
pub const SHORTCUT: i32 = 5;

/// The group's name, and what it is.
pub const GROUP: &str = "Handy extras";
const ABOUT: &str = "Done by VANTA while it runs; those of the mouse pause while a game is in front. Turning one off is instant.";

/// The row of the sticking windows: its name, its sentence, its choices.
pub const STICK: &str = "Windows that stick";
const STICK_WHAT: &str =
    "A window you drag or resize stops at an edge it comes near. Hold Alt to place it freely.";
pub const MODES: [(Mode, &str); 3] = [
    (Mode::Off, "Off"),
    (Mode::Edges, "The screen's edges"),
    (Mode::Windows, "Edges and other windows"),
];

/// An extra with a switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Extra {
    VolumeWheel,
    MiddleClose,
    HideFilled,
    AltDrag,
    WheelOpacity,
}

impl Extra {
    /// In the page's order: the taskbar's, then the windows'.
    pub const ALL: [Extra; 5] = [
        Extra::VolumeWheel,
        Extra::MiddleClose,
        Extra::HideFilled,
        Extra::AltDrag,
        Extra::WheelOpacity,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Extra::VolumeWheel => "Volume on the taskbar",
            Extra::MiddleClose => "Middle click closes the app",
            Extra::HideFilled => "Taskbar hides for full windows",
            Extra::AltDrag => "Alt + drag moves windows",
            Extra::WheelOpacity => "Wheel makes windows see-through",
        }
    }

    pub fn what(self) -> &'static str {
        match self {
            Extra::VolumeWheel => {
                "Scroll the mouse wheel over the taskbar to turn the volume up or down."
            }
            Extra::MiddleClose => "Middle-click a running app on the taskbar to close its window instead of opening another one.",
            Extra::HideFilled => {
                "The taskbar stays in view and slides away, on every screen, only while a window fills one."
            }
            Extra::AltDrag => "Hold Alt and drag anywhere in a window to move it. One that is maximised stays.",
            Extra::WheelOpacity => "Hold Ctrl + Shift and scroll over a window to make it more or less see-through.",
        }
    }

    pub fn on(self, s: &Settings) -> bool {
        match self {
            Extra::VolumeWheel => s.tweak_volume_wheel,
            Extra::MiddleClose => s.tweak_middle_close,
            Extra::HideFilled => s.tweak_hide_filled,
            Extra::AltDrag => s.tweak_alt_drag,
            Extra::WheelOpacity => s.tweak_wheel_opacity,
        }
    }

    fn put(self, s: &mut Settings, on: bool) {
        match self {
            Extra::VolumeWheel => s.tweak_volume_wheel = on,
            Extra::MiddleClose => s.tweak_middle_close = on,
            Extra::HideFilled => s.tweak_hide_filled = on,
            Extra::AltDrag => s.tweak_alt_drag = on,
            Extra::WheelOpacity => s.tweak_wheel_opacity = on,
        }
    }

    /// The option the conflicts table knows it as.
    fn feature(self) -> Option<Feature> {
        match self {
            Extra::HideFilled => Some(Feature::TaskbarForFull),
            Extra::WheelOpacity => Some(Feature::SeeThrough),
            _ => None,
        }
    }
}

/// What is done now for the choices.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Doing {
    /// The mouse is listened to for this, outside VANTA's windows.
    pub mouse: Wants,
    /// Windows' taskbar hides for full windows.
    pub hide_filled: bool,
    /// The VANTA bar moves the volume and closes apps itself.
    pub bar_volume: bool,
    pub bar_close: bool,
}

impl Doing {
    /// What the settings ask for, with the VANTA `bar` or without it.
    fn of(s: &Settings, bar: bool) -> Self {
        Self {
            mouse: Wants::of(s, bar),
            hide_filled: s.tweak_hide_filled && !bar,
            bar_volume: s.tweak_volume_wheel && bar,
            bar_close: s.tweak_middle_close && bar,
        }
    }
}

static DOING: Mutex<Option<Doing>> = Mutex::new(None);
/// Tests: what would be done is only said ([`doing`]), never done.
static FAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tests: from now on (`on`) nothing is listened to and no window or
/// taskbar changes; [`doing`] says what would be done.
#[doc(hidden)]
pub fn use_fake(on: bool) {
    FAKE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// What is done now for the choices.
pub fn doing() -> Doing {
    DOING.lock_safe().unwrap_or_default()
}

/// The VANTA bar came or went: what is done for the taskbar moves to it,
/// or back.
pub fn bar_changed() {
    let followed = DOING.lock_safe().is_some();
    if followed {
        follow();
    }
}

/// Does what the settings say from now on: at start, and after a change.
pub fn follow() {
    let s = vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default();
    let now = Doing::of(&s, super::bar::on());
    *DOING.lock_safe() = Some(now);
    if FAKE.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    mouse::follow(now.mouse);
    crate::taskbar_extras::set_hide_when_filled(now.hide_filled);
    window_snap::start();
}

/// VANTA quits: the taskbar and the windows are as they were.
pub fn end() {
    crate::taskbar_extras::leave();
    crate::tweaks::restore_windows();
}

/// The windows made see-through or kept on top are as they were ("Reset
/// everything").
pub fn restore_windows() {
    if !FAKE.load(std::sync::atomic::Ordering::Relaxed) {
        crate::tweaks::restore_windows();
    }
}

/// Turns `extra` on or off, and saves it.
pub fn set(extra: Extra, on: bool) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    extra.put(&mut s, on);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("tweaks", &e);
    }
    follow();
    super::conflicts::changed();
}

/// The shortcut: the window in front kept on top of the others, or let go;
/// a toast (shown with `ui`, made only then) names it and says which.
/// True when a toast showed.
pub fn keep_on_top(ui: &dyn Fn() -> WinResult<Rc<Ui>>) -> WinResult<bool> {
    let name = crate::tweaks::title_in_front();
    // Windows lets VANTA change no window of a program run as
    // administrator, and the desktop has none: said, not silent.
    let says = match crate::tweaks::toggle_on_top() {
        Some(on) => kept(on, &name),
        None => Message::new(
            Icon::PinOff,
            tr("This window can't be kept on top"),
            tr("Windows lets no program move the desktop, or a window run as administrator."),
        ),
    };
    super::toasts::show(&ui()?, says)?;
    Ok(true)
}

/// The toast of [`keep_on_top`] for the window named `name`.
pub fn kept(on: bool, name: &str) -> Message {
    let (icon, title) = if on {
        (Icon::Pin, "Kept on top")
    } else {
        (Icon::PinOff, "No longer on top")
    };
    Message::new(icon, tr(title), name)
}

/// The group on the Tweaks page.
pub struct Group {
    pub holder: NodeId,
    pub card: SettingGroup,
}

/// Whether each row, in order (the switches, then the sticking windows),
/// is on now: for the page's Applied chip.
pub fn states() -> [bool; Extra::ALL.len() + 1] {
    let s = vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default();
    let mut on = [false; Extra::ALL.len() + 1];
    for (o, e) in on.iter_mut().zip(Extra::ALL) {
        *o = e.on(&s);
    }
    on[Extra::ALL.len()] = window_snap::current().mode != Mode::Off;
    on
}

/// Each row's name and sentence, in the same order.
pub fn words() -> [(&'static str, &'static str); Extra::ALL.len() + 1] {
    let mut out = [(STICK, STICK_WHAT); Extra::ALL.len() + 1];
    for (o, e) in out.iter_mut().zip(Extra::ALL) {
        *o = (e.title(), e.what());
    }
    out
}

/// Makes the group for the Tweaks page (`page`, named `named` in the
/// index); the page puts it in its list.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    page: usize,
    named: &'static str,
    index: &mut Index<Spot>,
) -> WinResult<Group> {
    let cx = Rc::clone(b.cx());
    let start = Props {
        align: Some((Align::Stretch, Align::Start)),
        ..Props::default()
    };
    let holder = b
        .tree()
        .add(Kind::Stack(Stack::column().gap(space::SCALE[2])), start);
    // The sentence belongs to the name: nearer to it than to the card.
    let head = b
        .tree()
        .add(Kind::Stack(Stack::column().gap(space::SCALE[0])), start);
    b.tree().append(holder, head);
    let name = Label::new(&cx, b.tree(), tr(GROUP), Style::BODY_STRONG, TEXT_PRIMARY).heading();
    b.tree().append(head, name.node());
    b.still(name);
    let about = Label::new(&cx, b.tree(), tr(ABOUT), Style::CAPTION, TEXT_SECONDARY);
    b.tree().append(head, about.node());
    b.still(about);

    let states = states();
    let mut rows = Vec::new();
    let mut spot = |title: &'static str, row: NodeId, control: NodeId| {
        index.add(
            title,
            arabic(title),
            (named, arabic(named)),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    };
    for (extra, on) in Extra::ALL.into_iter().zip(states) {
        let toggle = Toggle::new(&cx, b.tree(), "")?.on(on);
        let row = SettingRow::new(
            &cx,
            b.tree(),
            None,
            tr(extra.title()),
            Some(tr(extra.what())),
            Trailing::Toggle(toggle.clone()),
        )?
        .wrap(b.tree());
        let row = match extra.feature() {
            Some(f) => super::conflicts::row(b, row, f, named, extra.title())?,
            None => row,
        };
        toggle.on_change(move |on| set(extra, on));
        spot(extra.title(), row.node(), toggle.node());
        rows.push(row);
    }
    let layer = b.layer().clone();
    let names: Vec<String> = MODES.iter().map(|(_, n)| tr(n).to_owned()).collect();
    let now = window_snap::current().mode;
    let chosen = MODES.iter().position(|(m, _)| *m == now);
    let stick = Select::new(&cx, &layer, b.tree(), tr(STICK), &names, chosen)?;
    stick.on_change(|i| {
        window_snap::save(&Saved {
            mode: MODES[i.min(MODES.len() - 1)].0,
        });
        follow();
    });
    let row = SettingRow::new(
        &cx,
        b.tree(),
        None,
        tr(STICK),
        Some(tr(STICK_WHAT)),
        Trailing::Control(stick.node()),
    )?
    .wrap(b.tree());
    spot(STICK, row.node(), stick.node());
    b.live(stick);
    rows.push(row);

    let card = SettingGroup::new(&cx, b.tree(), tr(GROUP), rows)?;
    b.tree().append(holder, card.node());
    b.live(card.clone());
    Ok(Group { holder, card })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_choice_is_its_own_setting() {
        for extra in Extra::ALL {
            let mut s = Settings::default();
            s.tweak_volume_wheel = false;
            assert!(Extra::ALL.iter().all(|e| !e.on(&s)));
            extra.put(&mut s, true);
            for e in Extra::ALL {
                assert_eq!(e.on(&s), e == extra, "{e:?} with {extra:?}");
            }
        }
    }

    /// The toast names the window; its words are never cut.
    #[test]
    fn the_toast_says_which_window_and_what_became_of_it() {
        for language in ["ar", "en"] {
            crate::i18n::set_language(language);
            let (on, off) = (kept(true, "Notes"), kept(false, "Notes"));
            assert_ne!(on.title, off.title);
            for m in [on, off] {
                assert_eq!(m.line, "Notes");
                assert_eq!(super::super::toasts::cut(&m), None);
            }
        }
    }

    /// The bar does the taskbar's two itself, and Windows' taskbar, which
    /// it hides, is left alone.
    #[test]
    fn the_vanta_bar_does_the_taskbars_extras_itself() {
        let mut s = Settings::default();
        for e in Extra::ALL {
            e.put(&mut s, true);
        }
        let without = Doing::of(&s, false);
        assert!(without.hide_filled && without.mouse.volume_wheel && without.mouse.middle_close);
        assert!(!without.bar_volume && !without.bar_close);
        let with = Doing::of(&s, true);
        assert!(!with.hide_filled && !with.mouse.volume_wheel && !with.mouse.middle_close);
        assert!(with.bar_volume && with.bar_close);
        assert!(with.mouse.alt_drag && with.mouse.wheel_opacity);
    }
}
