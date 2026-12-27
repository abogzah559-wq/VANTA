//! VANTA's installer (`03` F5), which is its uninstaller too.
//!
//! What it does to the PC is in parts of its own, each tried with
//! stand-ins: [`install`] (every step with its way back, [`journal`]),
//! [`person`] (what is the person's own), [`work`] (the part with
//! administrator rights), [`flow`] (a whole install or removal). [`window`]
//! is what is seen of it.

#![cfg(windows)]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod args;
pub mod flow;
pub mod install;
pub mod journal;
pub mod keys;
pub mod launch;
pub mod options;
pub mod payload;
pub mod person;
pub mod places;
pub mod processes;
pub mod rights;
pub mod services;
mod sheet;
pub mod tasks;
pub mod window;
pub mod work;

use args::Args;
use flow::{code, Installed, Removed};

/// `what` failed with `e`: in VANTA's log where there is one. A first
/// install leaves no folder behind for it.
pub(crate) fn note(what: &str, e: &dyn std::fmt::Display) {
    if vanta_core::paths::data_dir().is_some_and(|d| d.is_dir()) {
        vanta::log::error(what, e);
    } else {
        eprintln!("vanta: {what}: {e}");
    }
}

/// What is loaded later on is looked for in Windows' own folder, never
/// beside this program (what it is linked with: `build.rs`).
#[allow(unsafe_code)]
pub fn only_windows_libraries() {
    use windows::Win32::System::LibraryLoader::{
        SetDefaultDllDirectories, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    // SAFETY: a plain call, before any thread or window of this program.
    if let Err(e) = unsafe { SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32) } {
        note("where libraries are looked for", &e);
    }
}

/// The installer's whole life; its exit code.
pub fn run(program: &str, args: &[String]) -> i32 {
    let args = match Args::read(program, args) {
        Ok(a) => a,
        Err(unknown) => {
            note("setup", &format!("{unknown}?"));
            return code::FAILED;
        }
    };
    if let Some(name) = &args.work {
        return work::serve(name);
    }
    if args.silent {
        return silent(&args);
    }
    let ran = vanta_ui::on_its_own_thread(|| window::run(&args).map_err(|e| e.to_string()));
    match ran.map_err(|e| e.to_string()).flatten() {
        Ok(()) => code::DONE,
        Err(e) => {
            note("setup", &e);
            code::FAILED
        }
    }
}

/// No window: says what it does on the console it was started from.
fn silent(args: &Args) -> i32 {
    let found = options::found(args.dir.as_deref());
    let mut said = None;
    let say = &mut |step: install::Step| {
        // Closing VANTA has two halves: told of once.
        if said.replace(step) != Some(step) {
            println!("{}", step.label());
        }
    };
    if args.uninstall {
        let Some(found) = found else {
            println!("no VANTA here");
            return code::FAILED;
        };
        return match flow::uninstall(&found, !args.keep_windows, !args.erase, say) {
            Removed::Done(notes, left) => {
                notes.iter().for_each(|n| println!("{}", n.label()));
                left.iter().for_each(|l| println!("left: {l}"));
                if left.is_empty() && notes.is_empty() {
                    code::DONE
                } else {
                    code::LEFT
                }
            }
            Removed::Declined => code::DECLINED,
            Removed::Failed(why) => {
                println!("{why}");
                code::FAILED
            }
        };
    }
    let o = args.options(found.as_ref());
    let ran = found.as_ref().is_some_and(|f| person::runs(&f.dir));
    match flow::install(&o, found.as_ref(), say) {
        Installed::Done(notes) => {
            notes.iter().for_each(|n| println!("{}", n.label()));
            if ran {
                let app = o.dir.join(vanta_core::files::PROGRAM);
                launch::start(&app, &[vanta_core::sign_in::BACKGROUND]);
            }
            code::DONE
        }
        Installed::Declined => code::DECLINED,
        Installed::Failed(f) => {
            println!("{}: {}", f.step.label(), f.why);
            f.back.iter().for_each(|b| println!("back: {}", b.label()));
            f.left.iter().for_each(|l| println!("left: {l}"));
            code::FAILED
        }
    }
}
