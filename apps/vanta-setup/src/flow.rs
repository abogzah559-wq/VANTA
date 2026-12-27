//! A whole install, and a whole removal: the part that needs rights, the
//! person's own, and VANTA closed before and opened after. The window and
//! the silent mode both run these; each blocks, off the window's thread.

use std::path::PathBuf;

use vanta::elevated::{AppSystem, Asked};
use vanta_core::files::{Part, PROGRAM};
use vanta_core::ledger::{Ledger, Target};

use crate::install::{Failure, Note, Step};
use crate::options::{Found, Options};
use crate::person::PutBack;
use crate::work::{self, Hands, No};
use crate::{launch, person};

/// How an install ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    Done(Vec<Note>),
    /// The person said no to Windows' question: nothing was done.
    Declined,
    Failed(Failure),
}

/// How a removal ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removed {
    /// With what did not go.
    Done(Vec<Note>, Vec<String>),
    Declined,
    Failed(String),
}

fn hands(everyone: bool) -> Result<Hands, No> {
    if everyone {
        work::with_rights()
    } else {
        Ok(Hands::Here)
    }
}

/// Puts VANTA on this PC as `o` says, over the one that was `found`.
pub fn install(o: &Options, found: Option<&Found>, on: &mut dyn FnMut(Step)) -> Installed {
    let mut hands = match hands(o.everyone) {
        Ok(h) => h,
        Err(No::Declined) => return Installed::Declined,
        Err(No::Failed(why)) => {
            return Installed::Failed(Failure {
                step: Step::Stop,
                why,
                back: Vec::new(),
                left: Vec::new(),
            })
        }
    };
    on(Step::Stop);
    let ran = found.is_some_and(|f| person::quit(&f.dir));
    let mut notes = match hands.install(o, on) {
        Ok(notes) => notes,
        Err(failure) => {
            // The VANTA before it is whole again, and runs as it did.
            if let Some(f) = found.filter(|_| ran) {
                launch::start(&f.dir.join(PROGRAM), &[vanta_core::sign_in::BACKGROUND]);
            }
            return Installed::Failed(failure);
        }
    };
    on(Step::Person);
    if person::at_the_desktop() {
        if left_out_now(o, found) {
            let failed = put_back(&mut hands, false);
            if !failed.is_empty() {
                crate::note("the microphone's effect", &failed.join("; "));
                notes.push(Note::Windows);
            }
        }
        notes.extend(person::settle(o));
    } else {
        notes.push(Note::OtherAccount);
    }
    Installed::Done(notes)
}

/// Whether the microphone was a part of the VANTA before and is none now:
/// Windows' audio would look for a library that is gone, and VANTA's page
/// has no switch any more to turn it off with.
fn left_out_now(o: &Options, found: Option<&Found>) -> bool {
    found.is_some_and(|f| f.microphone) && !o.wants(Part::Microphone)
}

/// Takes the VANTA that was `found` off this PC. With `windows_back`
/// everything it changed in Windows is put back first; else only what does
/// not work without it (the microphone's effect). Its settings stay when
/// `keep`.
pub fn uninstall(
    found: &Found,
    windows_back: bool,
    keep: bool,
    on: &mut dyn FnMut(Step),
) -> Removed {
    let mut hands = match hands(found.everyone) {
        Ok(h) => h,
        Err(No::Declined) => return Removed::Declined,
        Err(No::Failed(why)) => return Removed::Failed(why),
    };
    let theirs = person::at_the_desktop();
    on(Step::Stop);
    person::quit(&found.dir);
    hands.stop(found.everyone);
    let mut notes = Vec::new();
    let mut back = if windows_back {
        PutBack::All
    } else {
        PutBack::Kept
    };
    if theirs {
        if windows_back {
            on(Step::Windows);
        }
        let failed = put_back(&mut hands, windows_back);
        if !failed.is_empty() {
            crate::note("putting Windows back", &failed.join("; "));
            notes.push(Note::Windows);
            back = PutBack::Partly;
        }
    }
    let left = hands.take_off(found.everyone, on);
    on(Step::Person);
    if theirs {
        let app: PathBuf = found.dir.join(PROGRAM);
        notes.extend(person::leave(&app, keep, back));
    } else {
        notes.push(Note::OtherAccount);
    }
    Removed::Done(notes, left)
}

/// Windows as it was before VANTA, or only its microphone; what failed.
fn put_back(hands: &mut Hands, all: bool) -> Vec<String> {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return Vec::new();
    };
    let mut sys = AppSystem::through(Box::new(|operations| match hands.write(operations) {
        Ok(exit) => Asked::Ended(exit),
        Err(why) => Asked::Unstarted(why),
    }));
    let mut ledger = match Ledger::open(&dir, &sys) {
        Ok(l) => l,
        Err(e) => return vec![e],
    };
    let failed = if all {
        let changed: Vec<Target> = ledger.entries().iter().map(|e| e.target.clone()).collect();
        let failed = ledger.undo_all(&mut sys);
        // Windows' taskbar and Start would keep the icons of a look.
        vanta::app_apply::refresh(&changed);
        failed
    } else if ledger.has(vanta::microphone::SOURCE) {
        ledger
            .undo(&mut sys, vanta::microphone::SOURCE)
            .err()
            .into_iter()
            .collect()
    } else {
        Vec::new()
    };
    failed
        .into_iter()
        .map(|f| format!("{}: {}", f.source, f.why))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The microphone unticked in an update while its effect was on: the
    /// effect's file went, and Windows was still told of it.
    #[test]
    fn a_microphone_left_out_now_goes_back_to_windows() {
        let there = Found {
            dir: r"C:\Program Files\VANTA".into(),
            everyone: true,
            version: "0.2.0".into(),
            driver: false,
            microphone: true,
            capture: true,
        };
        let mut o = Options::first(Some(&there));
        assert!(!left_out_now(&o, Some(&there)));
        o.microphone = false;
        assert!(left_out_now(&o, Some(&there)));
        assert!(!left_out_now(&o, None), "nothing was there");
        let without = Found {
            microphone: false,
            ..there
        };
        assert!(!left_out_now(&o, Some(&without)));
    }
}

/// The silent mode's exit code of each end.
pub mod code {
    pub const DONE: i32 = 0;
    pub const FAILED: i32 = 1;
    pub const DECLINED: i32 = 2;
    /// Taken off, but something stayed.
    pub const LEFT: i32 = 3;
}
