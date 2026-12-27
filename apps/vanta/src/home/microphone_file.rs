//! One microphone's sound in a file, `.vantamic` (`06` M3): saved for
//! another PC or a friend, and taken from one, with a way back.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::tokens::space;
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingRow, Trailing};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::toast::Message;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::aesthetics_kits::UNDO_FOR;
use super::microphone_page::{self as page, Found};
use super::microphone_sound::{guid, kept, log, put};
use crate::file_dialog::Owner;
use crate::i18n::{tr, trf};
use crate::microphone::sound::{self, Kept};

pub(super) const NAME: &str = "Settings file";
const UNSAVED: &str = "The settings couldn't be saved there.";
const NOT_OURS: &str = "That file isn't a microphone's settings VANTA can read.";

struct Row {
    cx: Rc<Context>,
    row: SettingRow,
}

thread_local! {
    /// The page's, while it is there.
    static ROW: RefCell<Weak<Row>> = RefCell::default();
}

fn shown() -> Option<Rc<Row>> {
    ROW.with(|r| r.borrow().upgrade())
}

impl Row {
    /// Says what went wrong (none: nothing did).
    fn say(&self, why: Option<&'static str>) {
        let row = self.row.clone();
        self.cx.change_tree(move |tree| {
            let note = why.map(|w| Note {
                level: Level::Danger,
                text: tr(w).to_owned(),
            });
            if let Err(e) = row.set_note(tree, note, false) {
                log(&e);
            }
        });
    }
}

fn save(to: &Path, kept: &Kept) -> std::io::Result<()> {
    vanta_core::settings::write_whole(to, sound::to_file(kept)?)
}

/// What the file at `from` brings; none of ours: none.
fn read(from: &Path) -> Option<Kept> {
    let long = std::fs::metadata(from).ok()?.len();
    let bytes = (long <= sound::MOST as u64).then(|| std::fs::read(from).ok())??;
    sound::from_file(&bytes)
}

/// The name a file is offered with: the microphone's, without what a
/// file's name may not have.
fn file_name(microphone: &str) -> String {
    let keep = |c: char| !c.is_control() && !r#"<>:"/\|?*"#.contains(c);
    let name: String = microphone.chars().filter(|c| keep(*c)).take(80).collect();
    let name = match name.trim().trim_end_matches('.') {
        "" => "VANTA",
        name => name,
    };
    format!("{name}.{}", sound::EXTENSION)
}

fn export() {
    let owner = Owner::clicked();
    let (kept, name) = (kept(), file_name(&page::name().unwrap_or_default()));
    let ask = move |mics: &dyn page::Mics| mics.save_as(&name, owner);
    let save = move |to: PathBuf| save(&to, &kept).is_ok();
    page::with_file(ask, save, |done| {
        if let (Some(row), Some(saved)) = (shown(), done) {
            row.say((!saved).then_some(UNSAVED));
        }
    });
}

fn import() {
    let owner = Owner::clicked();
    let ask = move |mics: &dyn page::Mics| mics.choose(owner);
    let read = |from: PathBuf| {
        let name = from.file_stem().unwrap_or_default().to_string_lossy();
        read(&from).map(|kept| (kept, name.into_owned()))
    };
    // The page may be about another once a file is chosen, or it is undone.
    let guid = guid();
    page::with_file(ask, read, move |done| {
        let (Some(row), Some(read)) = (shown(), done) else {
            return;
        };
        row.say(read.is_none().then_some(NOT_OURS));
        if let (Some((new, name)), Some(guid)) = (read, guid) {
            let old = sound::of(&guid);
            put(&guid, from_another(new, &old));
            let said = message(&name);
            let undo = move || put(&guid, old);
            if let Err(e) = super::toasts::show_with(&row.cx.ui, said, undo) {
                log(&e);
            }
        }
    });
}

/// `new` on the microphone that has `old`: on or off as it is, in the room
/// it is in, and with the user's own settings behind a profile.
fn from_another(mut new: Kept, old: &Kept) -> Kept {
    new.sound.on = old.sound.on;
    new.sound.room = old.sound.room;
    new.own = new.profile.and_then(|_| old.mine());
    new
}

fn message(name: &str) -> Message {
    let says = trf("The microphone sounds as in “{}” now.", &[&name]);
    Message::new(Icon::CircleCheck, tr("Settings imported"), says)
        .tone(Tone::Ok)
        .action(tr("Undo"))
        .lasts(UNDO_FOR)
}

/// The row, and what the search finds of it.
pub(super) fn row(b: &mut Builder) -> Result<(SettingRow, Found)> {
    let cx = Rc::clone(b.cx());
    let both = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::default(),
    );
    let out = Button::new(&cx, b.tree(), tr("Export…"), Variant::Secondary)?;
    let into = Button::new(&cx, b.tree(), tr("Import…"), Variant::Secondary)?;
    for button in [&out, &into] {
        b.tree().append(both, button.node());
        b.live(button.clone());
    }
    let says = tr("This sound for another PC. What VANTA learned of your room stays here.");
    let trailing = Trailing::Control(both);
    let row = SettingRow::new(&cx, b.tree(), None, tr(NAME), Some(says), trailing)?
        .noted(b.tree(), None)?;
    out.on_invoke(export);
    into.on_invoke(import);
    let kept = Rc::new(Row {
        cx,
        row: row.clone(),
    });
    ROW.with(|r| *r.borrow_mut() = Rc::downgrade(&kept));
    b.keep(kept);
    let found = (NAME, row.node(), out.node());
    Ok((row, found))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_audio::settings::Profile;

    #[test]
    fn a_file_has_a_name_windows_takes() {
        assert_eq!(file_name("Desk: mic? (USB)"), "Desk mic (USB).vantamic");
        assert_eq!(file_name("//"), "VANTA.vantamic");
        assert_eq!(file_name("Mic."), "Mic.vantamic");
        assert!(file_name(&"x".repeat(500)).len() < 100);
    }

    #[test]
    fn what_is_saved_is_read_again_and_the_room_stays() {
        let dir = std::env::temp_dir().join(format!("vanta-mic-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = dir.join("one.vantamic");
        let mut kept = Kept::from(Profile::Streaming);
        kept.change(|k| k.sound.air = 0.4);
        save(&at, &kept).unwrap();
        let mut here = Kept::default();
        here.sound.on = false;
        here.sound.room = [0.25; vanta_audio::quiet::BANDS];
        let now = from_another(read(&at).unwrap(), &here);
        assert_eq!(now.sound.air, 0.4);
        assert_eq!((now.sound.on, now.sound.room), (false, here.sound.room));
        // A profile's file leaves the user's own settings to come back to.
        let mut back = from_another(Kept::from(Profile::Chat), &now);
        back.turn_back();
        assert_eq!(back.sound, now.sound);
        // Another file is none of ours, however long.
        std::fs::write(&at, vec![b'x'; 200_000]).unwrap();
        assert_eq!(read(&at), None);
        assert_eq!(read(&dir.join("none.vantamic")), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
