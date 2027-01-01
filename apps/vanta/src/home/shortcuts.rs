//! The Shortcuts page (`07` P5): each action VANTA runs with its shortcut
//! in a hotkey field, set by pressing it (any key or combination, the
//! mouse's buttons 4 and 5 too), and what the new one means under the
//! field: another of VANTA's actions has it (Swap, Replace), Windows keeps
//! it, or another program holds it (the one before stays). VANTA's panic
//! key, which is fixed, is shown with them. Restore defaults, and a cheat
//! sheet to look at or print.
//!
//! What the keys do is [`super::keys`]'s; the page is built again after
//! each change, the focus back where it was.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use vanta_core::conflicts::Feature;
use vanta_core::shortcut::{Action, Shortcut, PANIC};
use vanta_ui::icon::Icon;
use vanta_ui::input::{By, Event, Interactive};
use vanta_ui::layout::{
    Align, Direction, Grid, GridCell, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Track, Tree,
};
use vanta_ui::scene::Scene;
use vanta_ui::text::Style;
use vanta_ui::tokens::widget::{FIELD_WIDTH, SCROLLBAR_STRIP};
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::dialog::Popover;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::hotkey::{Hotkey, HotkeyField, HotkeyWords};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::status::KeyCap;
use vanta_ui::widgets::{Access, Pin, Widget};
use vanta_ui::{Ui, Window};
use windows::core::Result;

use super::keys::{self, Caution, Verdict};
use super::options::Index;
use super::page::{columns, over_all, Frame};
use super::pages;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, is_arabic, tr, trf};

/// The page, as the window's index names it.
const PAGE: &str = "Shortcuts";

/// What a row says under its field after a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// VANTA's panic key.
    Panic,
    /// Windows keeps the keys pressed: what Windows does with them.
    Windows(Shortcut, &'static str),
    /// Another program holds the keys pressed; the one before stays.
    Held { keys: Shortcut, before: bool },
    /// Another of VANTA's actions has it: Swap or Replace.
    Taken(Action),
    /// Kept, with a caution.
    Kept(Caution),
}

/// Where the focus goes once the page is built again.
#[derive(Debug, Clone, Copy)]
enum Focus {
    Field(Action),
    Swap,
    Restore,
}

#[derive(Default)]
struct State {
    said: Vec<(Action, Said)>,
    /// A shortcut pressed for an action that another of VANTA's actions
    /// has, waiting for Swap or Replace.
    pending: Option<(Action, Shortcut)>,
    focus: Option<Focus>,
    /// What the last build made: each action's field, Swap (or Replace),
    /// Restore defaults.
    fields: Vec<(Action, NodeId)>,
    swap: Option<NodeId>,
    restore: Option<NodeId>,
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

/// Where the focus goes now that the page was built again, once.
pub fn focus_after() -> Option<NodeId> {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match s.focus.take()? {
            Focus::Field(a) => s.fields.iter().find(|(f, _)| *f == a).map(|(_, n)| *n),
            Focus::Swap => s.swap,
            Focus::Restore => s.restore,
        }
    })
}

/// What `action`'s row says now (tests).
pub fn said(action: Action) -> Option<Said> {
    STATE.with(|s| {
        s.borrow()
            .said
            .iter()
            .find(|(a, _)| *a == action)
            .map(|(_, w)| *w)
    })
}

/// Forgets what the rows say (tests, and a new window).
pub fn forget() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.said.clear();
        s.pending = None;
    });
}

/// The page built again once the input it is handling is done.
fn rebuild_later() {
    let ui = STATE.with(|s| s.borrow().ui.clone());
    let Some(poster) = ui.upgrade().and_then(|ui| ui.poster().ok()) else {
        return;
    };
    poster.post(|| {
        let hook = STATE.with(|s| s.borrow().rebuild.clone());
        if let Some(f) = hook {
            f();
        }
    });
}

/// `action`'s row says `said` (none: nothing).
fn say(action: Action, said: Option<Said>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.said.retain(|(a, _)| *a != action);
        if let Some(w) = said {
            s.said.push((action, w));
        }
    });
}

/// The user set `action`'s field to `hotkey`.
fn changed(action: Action, hotkey: Option<Hotkey>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        // A shortcut that waited goes, and what its row said with it.
        s.pending = None;
        s.said.retain(|(_, w)| !matches!(w, Said::Taken(_)));
        s.focus = Some(Focus::Field(action));
    });
    let Some(hotkey) = hotkey else {
        keys::set(action, None);
        say(action, None);
        rebuild_later();
        return;
    };
    let chord = keys::from_field(hotkey);
    let now = keys::now();
    let before = now.get(action);
    let said = match keys::judge(&now, action, chord) {
        Verdict::Same => None,
        Verdict::Restore => Some(Said::Panic),
        Verdict::Windows(what) => Some(Said::Windows(chord, what)),
        Verdict::Held => Some(Said::Held {
            keys: chord,
            before: before.is_some(),
        }),
        Verdict::Taken(other) => {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.pending = Some((action, chord));
                s.focus = Some(Focus::Swap);
            });
            Some(Said::Taken(other))
        }
        Verdict::Free(caution) => {
            keys::set(action, Some(chord));
            if keys::refused(action) {
                // Taken by another program meanwhile.
                keys::set(action, before);
                Some(Said::Held {
                    keys: chord,
                    before: before.is_some(),
                })
            } else {
                caution.map(Said::Kept)
            }
        }
    };
    say(action, said);
    rebuild_later();
}

/// Swap or Replace, for the shortcut waiting.
fn settle(swap: bool) {
    let Some((action, chord)) = STATE.with(|s| s.borrow_mut().pending.take()) else {
        return;
    };
    let Some(Said::Taken(other)) = said(action) else {
        return;
    };
    if swap {
        keys::swap(action, chord, other);
    } else {
        keys::replace(action, chord, other);
    }
    say(action, keys::caution(chord).map(Said::Kept));
    say(other, None);
    STATE.with(|s| s.borrow_mut().focus = Some(Focus::Field(action)));
    rebuild_later();
}

/// Restore defaults.
fn restore() {
    forget();
    keys::restore();
    STATE.with(|s| s.borrow_mut().focus = Some(Focus::Restore));
    rebuild_later();
}

/// `chord` as its field writes it ("Ctrl+Alt+K").
fn named(chord: Shortcut) -> String {
    keys::caps(chord).join("+")
}

/// Why `action`'s keys do nothing now though they are free: what they open
/// is off, and VANTA leaves them to other programs until it is on.
fn asleep(action: Action) -> Option<&'static str> {
    match action {
        Action::Island if !super::island::on() => Some(
            "The island is off, so these keys do nothing now. Turn it on in Island.",
        ),
        Action::Widgets if !crate::widgets::current().on => Some(
            "The widgets panel is off, so these keys do nothing now. Turn it on in Aesthetics › Widgets.",
        ),
        Action::MicrophoneRaw if !super::microphone_page::processed() => Some(
            "VANTA doesn't process a microphone now, so these keys do nothing. Turn it on in Microphone.",
        ),
        Action::SaveReplay
        | Action::SaveHalfMinute
        | Action::SaveMinute
        | Action::SaveFiveMinutes
            if !replays() =>
        {
            Some("Instant replay is off, so there is nothing to save. Turn it on in Capture.")
        }
        _ => None,
    }
}

/// Whether instant replay is on.
fn replays() -> bool {
    vanta_core::paths::data_dir()
        .is_some_and(|dir| vanta_core::settings::load_settings(&dir).capture_replay)
}

/// What a shortcut opens was turned on or off: the page says so.
pub(super) fn follow() {
    rebuild_later();
}

/// What `action`'s row says under its field, `chord` being its shortcut.
fn note(action: Action, chord: Option<Shortcut>) -> Option<Note> {
    let danger = |text: String| Note {
        level: Level::Danger,
        text,
    };
    let Some(said) = said(action) else {
        // Held when VANTA last tried: it does nothing now.
        chord?;
        if keys::refused(action) {
            return Some(danger(tr("Another program holds this shortcut, so it does nothing now. Press other keys.").to_owned()));
        }
        return asleep(action).map(|why| Note {
            level: Level::Info,
            text: tr(why).to_owned(),
        });
    };
    Some(match said {
        Said::Panic => danger(trf(
            "{} is VANTA's panic key and can't do anything else. Press other keys.",
            &[&named(PANIC)],
        )),
        Said::Windows(keys, what) => danger(trf(
            "Windows keeps {}: it {}. Press other keys.",
            &[&named(keys), &tr(what)],
        )),
        Said::Held { keys, before: true } => danger(trf(
            "Another program already holds {}, so the one before stays.",
            &[&named(keys)],
        )),
        Said::Held {
            keys,
            before: false,
        } => danger(trf(
            "Another program already holds {}. Press other keys.",
            &[&named(keys)],
        )),
        Said::Taken(other) => danger(trf(
            "“{}” already uses this shortcut.",
            &[&tr(keys::title(other))],
        )),
        Said::Kept(Caution::Win) => Note {
            level: Level::Warn,
            text: tr("Windows may take shortcuts with the Windows key before VANTA.").to_owned(),
        },
        Said::Kept(Caution::Types) => Note {
            level: Level::Warn,
            text: tr("This key types in other programs; while VANTA has it, they don't get it.")
                .to_owned(),
        },
    })
}

/// The group of the page `action` is in.
fn kind(action: Action) -> &'static str {
    match action {
        Action::Overlay
        | Action::Island
        | Action::Widgets
        | Action::Settings
        | Action::PinOnTop => "General",
        Action::Microphone | Action::HoldToTalk | Action::HoldToMute | Action::MicrophoneRaw => {
            "Microphone"
        }
        _ => "Capture",
    }
}

/// What each action's row shows.
struct Shown {
    icon: Icon,
    caption: &'static str,
}

fn shown(action: Action) -> Shown {
    match action {
        Action::Overlay => Shown {
            icon: Icon::Gauge,
            caption: "Shows or hides the readings over your games.",
        },
        Action::Island => Shown {
            icon: Icon::PanelTop,
            caption: "Opens the island's panel, or closes it, while the island is on.",
        },
        Action::Widgets => Shown {
            icon: Icon::SquareStack,
            caption: "Opens the widgets panel, or closes it, while the widgets are on.",
        },
        Action::PinOnTop => Shown {
            icon: Icon::Pin,
            caption: "Keeps the window in front above the others; press it again to let it go.",
        },
        Action::CapturePanel => Shown {
            icon: Icon::Video,
            caption: "Replay, recording and screenshots in one panel, over your game.",
        },
        Action::Gallery => Shown {
            icon: Icon::LayoutGrid,
            caption: "Your clips, recordings and screenshots.",
        },
        Action::SaveReplay => Shown {
            icon: Icon::RotateCcwClock,
            caption: "Saves all that instant replay has.",
        },
        Action::SaveHalfMinute | Action::SaveMinute | Action::SaveFiveMinutes => Shown {
            icon: Icon::RotateCcwClock,
            caption: "A shorter clip from instant replay.",
        },
        Action::RecordVideo => Shown {
            icon: Icon::Video,
            caption: "Records what is in front of you until you press it again.",
        },
        Action::MutePc => Shown {
            icon: Icon::VolumeX,
            caption: "What you hear stays as it is.",
        },
        Action::MuteVoice => Shown {
            icon: Icon::MicOff,
            caption: "What others hear stays as it is.",
        },
        Action::HoldRecording => Shown {
            icon: Icon::Pause,
            caption: "Press it again to go on. Instant replay isn't paused.",
        },
        Action::MarkRecording => Shown {
            icon: Icon::Pin,
            caption: "A chapter of the recording begins there.",
        },
        Action::Screenshot => Shown {
            icon: Icon::Camera,
            caption: "The game in front of you, or the screen the pointer is on.",
        },
        Action::ScreenshotPart => Shown {
            icon: Icon::Camera,
            caption: "You draw the part on the screen first.",
        },
        Action::ScreenshotWindow => Shown {
            icon: Icon::Camera,
            caption: "Only the window in front of you, whatever is around it.",
        },
        Action::Microphone => Shown {
            icon: Icon::MicOff,
            caption: "In every app at once. Press it again to be heard.",
        },
        Action::HoldToTalk => Shown {
            icon: Icon::Mic,
            caption: "You are heard only while you hold it; muted from its first use on.",
        },
        Action::HoldToMute => Shown {
            icon: Icon::MicOff,
            caption: "Nobody hears you while you hold it: a cough, a word to the side.",
        },
        Action::MicrophoneRaw => Shown {
            icon: Icon::AudioLines,
            caption: "Apps hear the microphone as it comes, until you press it again.",
        },
        _ => Shown {
            icon: Icon::Settings,
            caption: "Opens this window from anywhere.",
        },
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

/// A field for `name`'s shortcut, showing `chord`.
fn field(b: &mut Builder, name: &str, chord: Option<Shortcut>) -> Result<HotkeyField> {
    let cx = Rc::clone(b.cx());
    HotkeyField::new(
        &cx,
        b.tree(),
        &HotkeyWords {
            name,
            placeholder: tr("None"),
            prompt: tr("Press the new shortcut…"),
        },
        keys::cap_name,
        chord.map(keys::to_field),
    )
}

/// `chord`'s caps in a row, as nothing to press.
pub(super) fn caps(b: &mut Builder, chord: Shortcut) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[1]).align(Align::Center)),
        Props::default(),
    );
    // Left to right in any language, as a field shows it: a right-to-left
    // row puts its first at the right.
    let mut names = keys::caps(chord);
    if cx.direction == Direction::Rtl {
        names.reverse();
    }
    for name in names {
        let cap = KeyCap::new(&cx, b.tree(), &name)?;
        b.tree().append(line, cap.node());
        b.still(cap);
    }
    Ok(line)
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.ui = Rc::downgrade(&cx.ui);
        s.fields.clear();
        s.swap = None;
        s.restore = None;
    });
    // What another program held may be free by now.
    keys::try_again();
    let now = keys::now();
    let pending = STATE.with(|s| s.borrow().pending);
    let column = b.tree().add(
        columns(space::SCALE[6]),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);

    // The page's own buttons, at the end of a line over the groups.
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    over_all(b.tree(), line);
    b.tree().append(column, line);
    let gap = b
        .tree()
        .add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
    b.tree().append(line, gap);
    let sheet = cheat_sheet(b, &now)?;
    b.tree().append(line, sheet);
    let reset = Button::new(&cx, b.tree(), tr("Restore defaults"), Variant::Secondary)?.describe(
        tr("Gives every action the shortcut it had when VANTA came."),
    );
    reset.on_invoke(restore);
    b.tree().append(line, reset.node());
    STATE.with(|s| s.borrow_mut().restore = Some(reset.node()));
    b.live(reset);

    let mut rows = Vec::new();
    for (i, action) in keys::SHOWN.into_iter().enumerate() {
        let title = keys::title(action);
        let looks = shown(action);
        let waiting = pending.filter(|(a, _)| *a == action).map(|(_, c)| c);
        let stored = now.get(action);
        let f = field(b, tr(title), waiting.or(stored))?;
        f.set_note(b.tree(), note(action, stored))?;
        f.on_change(move |h| changed(action, h));
        // Under the field, as wide: its note, then Swap and Replace while
        // a shortcut waits; the row grows to hold them.
        let under = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[2]).align(Align::Stretch)),
            Props {
                min: Size::new(FIELD_WIDTH, 0.0),
                max: Size::new(FIELD_WIDTH, f32::INFINITY),
                ..Props::default()
            },
        );
        let note_line = f.note_node();
        b.tree().detach(note_line);
        b.tree().append(under, note_line);
        if let (Some(_), Some(Said::Taken(other))) = (waiting, said(action)) {
            choice(b, under, other, stored)?;
        }
        let row = SettingRow::new(
            &cx,
            b.tree(),
            Some(looks.icon),
            tr(title),
            Some(tr(looks.caption)),
            Trailing::Control(f.node()),
        )?;
        let row = super::conflicts::row(b, row, Feature::Shortcut(action), PAGE, title)?
            .under_control(b.tree(), under);
        index.add(
            title,
            arabic(title),
            (PAGE, arabic(PAGE)),
            Spot {
                page,
                row: row.node(),
                scroll: Some(frame.scroll().clone()),
                control: Some(f.field_node()),
            },
        );
        STATE.with(|s| s.borrow_mut().fields.push((action, f.field_node())));
        b.live(f);
        rows.push(row);
        // The last of its kind: they are a group.
        let kind = kind(action);
        if keys::SHOWN
            .get(i + 1)
            .is_none_or(|a| self::kind(*a) != kind)
        {
            let part = b.tree().add(
                Kind::Stack(Stack::column().gap(space::SCALE[3])),
                Props::aligned(Align::Stretch, Align::Start),
            );
            b.tree().append(column, part);
            let name = Label::new(&cx, b.tree(), tr(kind), Style::TITLE, TEXT_PRIMARY).heading();
            b.tree().append(part, name.node());
            b.still(name);
            let rows = std::mem::take(&mut rows);
            let group = SettingGroup::new(&cx, b.tree(), tr(kind), rows)?;
            b.tree().append(part, group.node());
            b.live(group);
        }
    }

    // The panic key: fixed, the guard's. Nothing to set: the row is read
    // as the text it is, its keys at its end.
    let keys_line = caps(b, PANIC)?;
    let row = SettingRow::new(
        &cx,
        b.tree(),
        Some(Icon::RotateCcw),
        tr("VANTA's panic key"),
        Some(tr(
            "Hides all VANTA shows and gives back the taskbar, even if VANTA hangs. It can't be changed.",
        )),
        Trailing::Nothing,
    )?
    .wrap(b.tree())
    .beside(b.tree(), keys_line);
    let group = SettingGroup::new(&cx, b.tree(), tr("In an emergency"), vec![row])?;
    b.tree().append(column, group.node());
    b.live(group);
    Ok(())
}

/// Swap and Replace under a field, in `holder`, for the shortcut waiting,
/// which `other` has; `before` is the field's action's shortcut.
fn choice(b: &mut Builder, holder: NodeId, other: Action, before: Option<Shortcut>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let line = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props {
            align: Some((Align::End, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(holder, line);
    let name = tr(keys::title(other));
    let mut first = None;
    if let Some(before) = before {
        let swap = Button::new(&cx, b.tree(), tr("Swap"), Variant::Secondary)?
            .describe(&trf("“{}” gets {} instead.", &[&name, &named(before)]));
        swap.on_invoke(|| settle(true));
        b.tree().append(line, swap.node());
        first = Some(swap.node());
        b.live(swap);
    }
    let replace = Button::new(&cx, b.tree(), tr("Replace"), Variant::Secondary)?
        .describe(&trf("“{}” is left without a shortcut.", &[&name]));
    replace.on_invoke(|| settle(false));
    b.tree().append(line, replace.node());
    let first = first.unwrap_or(replace.node());
    b.live(replace);
    STATE.with(|s| s.borrow_mut().swap = Some(first));
    Ok(())
}

/// The cheat sheet: a button that opens a popover with every action's
/// shortcut, and Print in it.
fn cheat_sheet(b: &mut Builder, now: &vanta_core::shortcut::Shortcuts) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let content = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Stretch)),
        Props::default(),
    );
    let popover = Popover::new(&cx, &layer, b.tree(), content, tr("Cheat sheet"))?;
    b.floating(popover.clone());
    let title = Label::new(
        &cx,
        b.tree(),
        tr("VANTA's shortcuts"),
        Style::BODY_STRONG,
        TEXT_PRIMARY,
    );
    b.tree().append(content, title.node());
    b.still(title);
    let grid = b.tree().add(
        Kind::Grid(
            Grid::new(vec![Track::Auto, Track::Auto]).gaps(space::SCALE[6], space::SCALE[3]),
        ),
        Props::default(),
    );
    let mut lines: Vec<(&str, Option<Shortcut>)> = keys::SHOWN
        .iter()
        .map(|&a| (keys::title(a), now.get(a)))
        .collect();
    lines.push(("VANTA's panic key", Some(PANIC)));
    for (r, (title, chord)) in lines.into_iter().enumerate() {
        let name = Label::new(&cx, b.tree(), tr(title), Style::BODY, TEXT_SECONDARY);
        b.tree().set_props(
            name.node(),
            Props {
                cell: GridCell::at(r, 0),
                align: Some((Align::Start, Align::Center)),
                ..Props::default()
            },
        );
        b.tree().append(grid, name.node());
        b.still(name);
        let keys_node = match chord {
            Some(c) => caps(b, c)?,
            None => {
                let none = Label::new(&cx, b.tree(), tr("None"), Style::BODY, TEXT_SECONDARY);
                let n = none.node();
                b.still(none);
                n
            }
        };
        b.tree().set_props(
            keys_node,
            Props {
                cell: GridCell::at(r, 1),
                align: Some((Align::Start, Align::Center)),
                ..Props::default()
            },
        );
        b.tree().append(grid, keys_node);
    }
    // The lines roll where the window is not high enough for them all, and
    // the scroll bar is beside the keys, not over them.
    let beside = b.tree().add(
        Kind::Leaf(Leaf::Fixed(Size::new(SCROLLBAR_STRIP, 0.0))),
        Props::default(),
    );
    let rolls = b.tree().add(Kind::Stack(Stack::row()), Props::default());
    b.tree().append(rolls, grid);
    b.tree().append(rolls, beside);
    let all = Size::new(f32::INFINITY, f32::INFINITY);
    let all = b.tree().desired(rolls, all).h;
    let scroll = ScrollView::new(&cx, b.tree(), rolls, tr("VANTA's shortcuts"))?;
    b.tree().set_props(
        scroll.node(),
        Props {
            flex: 1.0,
            max: Size::new(f32::INFINITY, all),
            ..Props::default()
        },
    );
    b.tree().append(content, scroll.node());
    b.live(scroll);
    let print = Button::new(&cx, b.tree(), tr("Print"), Variant::Secondary)?
        .describe(tr("Opens the sheet in your browser, ready to print."));
    let lines_now = now.clone();
    print.on_invoke(move || print_sheet(&lines_now));
    let print_node = print.node();
    b.tree().set_props(
        print_node,
        Props {
            align: Some((Align::End, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(content, print_node);
    b.live(print);
    let open = Button::new(&cx, b.tree(), tr("Cheat sheet"), Variant::Secondary)?
        .describe(tr("Every shortcut on one sheet, to look at or print."));
    let node = open.node();
    b.live(Opener::new(open, move |window, frame, keyboard| {
        popover.open(window, frame, Some(print_node), keyboard);
    }));
    Ok(node)
}

/// `text` safe inside HTML.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The printed sheet: every action's shortcut, in the app's language.
pub fn sheet_html(now: &vanta_core::shortcut::Shortcuts) -> String {
    let (lang, dir) = if is_arabic() {
        ("ar", "rtl")
    } else {
        ("en", "ltr")
    };
    let title = escape(tr("VANTA's shortcuts"));
    let mut rows = String::new();
    let lines = keys::SHOWN
        .iter()
        .map(|&a| (keys::title(a), now.get(a)))
        .chain([("VANTA's panic key", Some(PANIC))]);
    for (name, chord) in lines {
        let keys_html = chord.map_or_else(
            || escape(tr("None")),
            |c| {
                keys::caps(c)
                    .iter()
                    .map(|k| format!("<kbd>{}</kbd>", escape(k)))
                    .collect::<Vec<_>>()
                    .join(" + ")
            },
        );
        rows.push_str(&format!(
            "<tr><td>{}</td><td dir=\"ltr\">{keys_html}</td></tr>\n",
            escape(tr(name))
        ));
    }
    format!(
        "<!DOCTYPE html>\n<html lang=\"{lang}\" dir=\"{dir}\">\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n<style>\nbody {{ font-family: \"Segoe UI\", sans-serif; margin: 2em; }}\ntd {{ padding: 0.4em 1.5em 0.4em 0; }}\nkbd {{ border: 1px solid; border-radius: 0.3em; padding: 0 0.4em; font-family: inherit; }}\n</style>\n</head>\n<body>\n<h1>{title}</h1>\n<table>\n{rows}</table>\n<script>print();</script>\n</body>\n</html>\n"
    )
}

/// Writes the sheet beside the settings and opens it in the browser, which
/// prints it.
fn print_sheet(now: &vanta_core::shortcut::Shortcuts) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let path = dir.join("shortcuts.html");
    if let Err(e) =
        std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, sheet_html(now)))
    {
        crate::log::error("shortcuts", &e);
        return;
    }
    let shown = keys::with_fake(|f| f.log.push(format!("print {}", path.display())));
    if shown.is_none() {
        crate::report::open(&path.to_string_lossy());
    }
}

/// Opens something under its button: given the window, the button's frame
/// and whether the keyboard did.
type Open = Box<dyn Fn(&Window, Rect, bool)>;

/// A button that opens something under it (the cheat sheet).
struct Opener {
    button: Button,
    frame: Cell<Rect>,
    open: Open,
}

impl Opener {
    fn new(button: Button, open: impl Fn(&Window, Rect, bool) + 'static) -> Self {
        Self {
            button,
            frame: Cell::new(Rect::default()),
            open: Box::new(open),
        }
    }
}

impl Widget for Opener {
    fn node(&self) -> NodeId {
        self.button.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        self.button.show(tree, scene)?;
        self.frame.set(tree.absolute(self.node()));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.button.place(tree)?;
        self.frame.set(tree.absolute(self.node()));
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.button.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let taken = self.button.input(window, event)?;
        match *event {
            Event::Invoke(n, by) if n == self.node() => {
                (self.open)(window, self.frame.get(), by != By::Pointer);
                Ok(true)
            }
            _ => Ok(taken),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        self.button.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.button.pin(pin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two of them were in English in the Arabic UI: the test of all texts
    /// sees none of a table.
    #[test]
    fn every_row_is_said_in_arabic_too() {
        for action in keys::SHOWN {
            for text in [keys::title(action), shown(action).caption] {
                assert_ne!(arabic(text), text);
            }
        }
    }

    #[test]
    fn every_row_says_what_its_own_action_does() {
        for action in keys::SHOWN {
            let settings = shown(action).caption == shown(Action::Settings).caption;
            assert_eq!(settings, action == Action::Settings, "{action:?}");
        }
    }

    #[test]
    fn the_printed_sheet_names_every_action_and_escapes_its_text() {
        let s = vanta_core::shortcut::Shortcuts::default();
        let html = sheet_html(&s);
        for action in keys::SHOWN {
            assert!(
                html.contains(&escape(tr(keys::title(action)))),
                "{action:?}"
            );
        }
        assert!(html.contains("<kbd>"));
        assert!(html.contains(&escape(tr("VANTA's panic key"))));
        assert_eq!(escape("<a & \"b\">"), "&lt;a &amp; &quot;b&quot;&gt;");
    }
}
