//! VANTA put on the PC, step by step, each taken back when a later one
//! fails; and VANTA's own part taken off again. What belongs to the person
//! rather than to the PC is in [`crate::person`].

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vanta_core::files::{self, Part, UNINSTALLER};
use winreg::RegKey;

use crate::journal::{Back, Journal};
use crate::options::{self, Options, KEY};
use crate::payload::Payload;
use crate::services::{self, Services};
use crate::{keys, places, rights};

/// One thing that is done, in the order they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Step {
    Stop,
    Files,
    Service,
    Register,
    Shortcuts,
    Driver,
    // Taking it off.
    Windows,
    Away,
    /// The person's own part, either way.
    Person,
}

impl Step {
    /// What the window says while it runs.
    pub fn label(self) -> &'static str {
        match self {
            Step::Stop => "Closing VANTA…",
            Step::Files => "Copying files…",
            Step::Service => "Starting the frame rate service…",
            Step::Register => "Telling Windows VANTA is here…",
            Step::Shortcuts => "Adding shortcuts…",
            Step::Driver => "Adding the processor's temperature…",
            Step::Windows => "Putting Windows back as it was…",
            Step::Away => "Removing files…",
            Step::Person => "Finishing…",
        }
    }
}

/// The steps an install with these choices takes.
pub fn steps(o: &Options) -> Vec<Step> {
    let mut all = vec![Step::Stop, Step::Files];
    if o.everyone {
        all.push(Step::Service);
    }
    all.extend([Step::Register, Step::Shortcuts]);
    if o.everyone && o.driver {
        all.push(Step::Driver);
    }
    all.push(Step::Person);
    all
}

/// The steps of taking VANTA off.
pub fn removal(windows_back: bool) -> Vec<Step> {
    let mut all = vec![Step::Stop];
    if windows_back {
        all.push(Step::Windows);
    }
    all.extend([Step::Away, Step::Person]);
    all
}

/// Something that did not go as chosen and stops nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Note {
    /// PawnIO's setup did not end well.
    Driver,
    /// VANTA will not start with Windows.
    SignIn,
    /// The desktop has no shortcut.
    Desktop,
    /// Another account said yes: what is the person's own was left.
    OtherAccount,
    /// Something in Windows did not go back as it was.
    Windows,
}

impl Note {
    pub fn label(self) -> &'static str {
        match self {
            Note::Driver => "The temperature driver could not be added. You can try again in VANTA, General.",
            Note::SignIn => "VANTA could not be set to start with Windows. Its switch is in VANTA, General.",
            Note::Desktop => "The desktop shortcut could not be made.",
            Note::OtherAccount => "Another account approved this, so your own shortcuts and settings were left as they are.",
            Note::Windows => "Some of Windows' settings could not be put back.",
        }
    }
}

/// An install that did not go through.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub step: Step,
    /// Windows' own words, or ours.
    pub why: String,
    /// What is as it was before.
    pub back: Vec<Back>,
    /// What could not be put back.
    pub left: Vec<String>,
}

/// The PC, as these steps change it (tests: a folder and stand-ins).
pub struct Pc {
    pub services: Box<dyn Services>,
    /// HKLM for everyone, HKCU for one person.
    pub hive: RegKey,
    /// The Start menu's list of apps.
    pub menu: Option<PathBuf>,
    /// Where 0.1.0 put its desktop shortcut.
    pub shared_desktop: Option<PathBuf>,
    /// Where 0.1.0 wrote its install down and kept its crash dumps.
    pub old_notes: Option<PathBuf>,
    /// Ends VANTA's programs in a folder.
    pub end: fn(&Path) -> Result<(), String>,
    /// Runs the driver's setup.
    pub driver: fn(&Path) -> bool,
    /// Takes scheduled tasks away: earlier versions', or all of VANTA's.
    pub old_tasks: fn() -> Result<(), String>,
    pub all_tasks: fn() -> Result<(), String>,
    /// Makes a folder only administrators may change.
    pub guard: fn(&Path) -> Result<(), String>,
    /// Takes the microphone's effect out of Windows, whoever put it there.
    pub effect: fn() -> Result<(), String>,
    /// [`options::fit`].
    pub fit: fn(&Path, Option<&Path>, bool) -> bool,
}

impl Pc {
    /// This one.
    pub fn here(everyone: bool) -> Pc {
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        Pc {
            services: Box::new(services::Windows),
            hive: RegKey::predef(if everyone {
                HKEY_LOCAL_MACHINE
            } else {
                HKEY_CURRENT_USER
            }),
            menu: places::start_menu(everyone),
            shared_desktop: places::desktop(true),
            old_notes: std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join(OLD_NOTES)),
            end: crate::processes::end_all,
            driver: vanta::driver::install_from,
            old_tasks: crate::tasks::remove_old,
            all_tasks: crate::tasks::remove_all,
            guard: rights::make,
            effect: vanta::microphone::take_out,
            fit: options::fit,
        }
    }
}

/// The frame rate service, and 0.1.0's sensors.
const FRAMES: &str = "vanta-fps";
const SENSORS: &str = "vanta-service";
const FRAMES_TITLE: &str = "VANTA FPS";
const FRAMES_ABOUT: &str = "Measures the frame rate of games for the VANTA overlay.";

/// Room kept free besides the files themselves.
const SPARE: u64 = 32 << 20;

/// 0.1.0's folder in the Start menu, with its uninstaller's shortcut; ours
/// is one shortcut in the list itself, as Windows asks of apps.
const OLD_MENU: &str = "VANTA";

/// 0.1.0's folder in `%ProgramData%`.
const OLD_NOTES: &str = "com.vanta.app";

/// What is said when the program itself was wrong.
pub const FAULT: &str = "the installer stopped by a fault of its own";

/// Puts VANTA on `pc`; `on` hears each step as it starts. The notes say
/// what did not go as chosen. After a failure everything is as it was.
pub fn install(
    pc: &Pc,
    o: &Options,
    payload: &mut Payload,
    on: &mut dyn FnMut(Step),
) -> Result<Vec<Note>, Failure> {
    let mut journal = Journal::default();
    let mut step = Step::Stop;
    let mut starts = |s: Step| {
        step = s;
        on(s);
    };
    // A fault of ours is a step that failed: what was done is taken back.
    let work = AssertUnwindSafe(|| put(pc, o, payload, &mut journal, &mut starts));
    let done = catch_unwind(work).unwrap_or_else(|_| Err(FAULT.to_owned()));
    match done {
        Ok(notes) => {
            journal.keep();
            Ok(notes)
        }
        Err(why) => {
            let taken = journal.take_back();
            Err(Failure {
                step,
                why,
                back: taken.back,
                left: taken.left,
            })
        }
    }
}

fn put(
    pc: &Pc,
    o: &Options,
    payload: &mut Payload,
    journal: &mut Journal,
    on: &mut dyn FnMut(Step),
) -> Result<Vec<Note>, String> {
    let before = options::found_in_hive(&pc.hive, o.everyone).map(|f| f.dir);
    if !options::safe_dir(&o.dir) || !(pc.fit)(&o.dir, before.as_deref(), o.everyone) {
        return Err(format!("{}{NOT_OURS}", o.dir.display()));
    }
    let version = payload.version();
    let mut notes = Vec::new();

    on(Step::Stop);
    let services = &pc.services;
    if o.everyone {
        for name in [FRAMES, SENSORS] {
            stop(services.as_ref(), name, journal)?;
        }
    }
    // A VANTA that was elsewhere is ended too.
    for dir in before.iter().chain([&o.dir]) {
        (pc.end)(dir)?;
    }

    on(Step::Files);
    let size = copy(pc, o, payload, journal)?;

    if o.everyone {
        on(Step::Service);
        service(pc, o, journal)?;
    }

    on(Step::Register);
    for path in [KEY, keys::UNINSTALL] {
        let was = keys::before(&pc.hive, path).map_err(|e| e.to_string())?;
        let hive = pc.hive.open_subkey("").map_err(|e| e.to_string())?;
        journal.done(Back::Registration, move || {
            keys::put_back(&hive, path, &was).map_err(|e| e.to_string())
        });
    }
    keys::write(&pc.hive, o, &version, size).map_err(|e| e.to_string())?;

    on(Step::Shortcuts);
    links(pc, o, journal)?;

    // From here on nothing fails: what is left of earlier versions, and
    // the driver, which other programs may use and which therefore is not
    // taken back.
    if o.everyone {
        let _ = (pc.old_tasks)();
        let _ = services.remove(SENSORS);
        let _ = keys::remove(&pc.hive, keys::DUMPS);
        pc.old_notes.iter().for_each(|d| places::take(d));
        if !o.wants(Part::Microphone) {
            let _ = (pc.effect)();
        }
        if o.driver {
            on(Step::Driver);
            if !(pc.driver)(&o.dir.join(files::DRIVER)) {
                notes.push(Note::Driver);
            }
        }
    }
    Ok(notes)
}

/// Stops the service `name`; taking back starts it again when it ran.
fn stop(services: &dyn Services, name: &'static str, journal: &mut Journal) -> Result<(), String> {
    let Some(was) = services.look(name)? else {
        return Ok(());
    };
    // Written down first: one that takes too long to stop still does, a
    // moment after the install has failed for it.
    if was.running {
        let again = services.again();
        journal.done(Back::Service, move || again.start(name));
    }
    services.stop(name)
}

/// What follows a folder VANTA does not go into: something else is in it.
pub const NOT_OURS: &str = ": is not a folder for VANTA";

/// What follows a drive's letter when it is too full: the window says it in
/// its own words.
pub const NO_ROOM: &str = ": has too little room";

/// The files, every one written whole beside its place before the first is
/// put there. What they take on the drive.
fn copy(pc: &Pc, o: &Options, payload: &mut Payload, journal: &mut Journal) -> Result<u64, String> {
    let names: Vec<&str> = o.files().map(|f| f.name).chain([UNINSTALLER]).collect();
    let size = payload.size(o);
    let letter = o.dir.to_string_lossy().chars().next().unwrap_or('C');
    if options::free(letter).is_some_and(|free| free < size + SPARE) {
        return Err(format!("{letter}{NO_ROOM}"));
    }
    if o.everyone && !rights::in_program_files(&o.dir) {
        let new = !o.dir.exists();
        if let Some(above) = o.dir.parent() {
            places::make_dir(above, journal)?;
        }
        (pc.guard)(&o.dir)?;
        if new {
            places::made_dir(&o.dir, journal);
        }
    } else {
        places::make_dir(&o.dir, journal)?;
    }
    let new = |name: &str| o.dir.join(format!("{name}.new"));
    for name in &names {
        let to = new(name);
        let written = payload.write(name, &to);
        // Moved into place it is no longer there: nothing to take back.
        journal.done(Back::Files, move || {
            let _ = std::fs::remove_file(&to);
            Ok(())
        });
        written?;
    }
    // Of earlier versions, or a part that is not wanted now.
    let unwanted = files::FILES.iter().filter(|f| !o.wants(f.part));
    for name in files::GONE.iter().copied().chain(unwanted.map(|f| f.name)) {
        places::set_aside(&o.dir.join(name), journal)?;
    }
    // Empty once what was put aside in it is gone.
    let themes = o.dir.join(files::THEMES);
    journal.after(move || {
        let _ = std::fs::remove_dir(themes);
    });
    for name in &names {
        places::put(&new(name), &o.dir.join(name), journal)?;
    }
    Ok(size)
}

fn service(pc: &Pc, o: &Options, journal: &mut Journal) -> Result<(), String> {
    let services = &pc.services;
    let was = services.look(FRAMES)?;
    let again = services.again();
    journal.done(Back::Service, move || match &was {
        Some(was) => {
            again.stop(FRAMES)?;
            again.put(FRAMES, FRAMES_TITLE, FRAMES_ABOUT, was)
        }
        None => again.remove(FRAMES),
    });
    let ours = services::frames(&o.dir.join(files::SERVICE));
    services.put(FRAMES, FRAMES_TITLE, FRAMES_ABOUT, &ours)?;
    services.start(FRAMES)
}

fn links(pc: &Pc, o: &Options, journal: &mut Journal) -> Result<(), String> {
    let Some(menu) = &pc.menu else {
        return Err("no Start menu".to_owned());
    };
    let link = menu.join(places::LINK);
    let new = menu.join(format!("{}.new", places::LINK));
    places::shortcut(&new, &o.dir.join(files::PROGRAM))?;
    let taken = new.clone();
    journal.done(Back::Shortcuts, move || {
        let _ = std::fs::remove_file(&taken);
        Ok(())
    });
    places::put(&new, &link, journal)?;
    // 0.1.0's: its folder there, and its shortcut on everyone's desktop
    // (ours is on the person's own).
    places::set_aside(&menu.join(OLD_MENU), journal)?;
    if o.everyone {
        if let Some(desktop) = &pc.shared_desktop {
            places::set_aside(&desktop.join(places::LINK), journal)?;
        }
    }
    Ok(())
}

/// Ends what runs of the VANTA in `dir`; returns what does not end. The
/// services are asked to stop, and first: the frame rate service ended by
/// force leaves its trace session behind, and once that is full, as nobody
/// reads it, no program on the PC can count a game's frames any more.
pub fn close(pc: &Pc, dir: &Path, everyone: bool) -> Vec<String> {
    let mut left = Vec::new();
    if everyone {
        for name in [FRAMES, SENSORS] {
            left.extend(pc.services.stop(name).err());
        }
    }
    left.extend((pc.end)(dir).err());
    left
}

/// Takes VANTA's part off `pc`: its service, its tasks, what Windows knows
/// of it, its shortcuts, then its files in `dir`. Goes on past what does
/// not go; returns that.
pub fn take_off(pc: &Pc, dir: &Path, everyone: bool, on: &mut dyn FnMut(Step)) -> Vec<String> {
    let mut left = Vec::new();
    let mut tried = |r: Result<(), String>| {
        if let Err(e) = r {
            left.push(e);
        }
    };
    on(Step::Away);
    if everyone {
        // Another account may have turned it on: its ledger is not here.
        tried((pc.effect)());
        for name in [FRAMES, SENSORS] {
            tried(pc.services.remove(name));
        }
        tried((pc.all_tasks)());
        tried(keys::remove(&pc.hive, keys::DUMPS).map_err(|e| e.to_string()));
        pc.old_notes.iter().for_each(|d| places::take(d));
    }
    tried((pc.end)(dir));
    for path in [keys::UNINSTALL, KEY] {
        tried(keys::remove(&pc.hive, path).map_err(|e| e.to_string()));
    }
    if let Some(menu) = &pc.menu {
        places::take(&menu.join(places::LINK));
        places::take(&menu.join(OLD_MENU));
    }
    if everyone {
        if let Some(desktop) = &pc.shared_desktop {
            places::take(&desktop.join(places::LINK));
        }
    }
    places::empty(dir);
    left
}

/// The parts of VANTA `o` leaves out because it is for one person only.
pub fn left_out(o: &Options) -> bool {
    files::FILES
        .iter()
        .any(|f| matches!(f.part, Part::Machine | Part::Microphone) && !o.wants(f.part))
        && !o.everyone
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{Kept, Service};
    use std::collections::BTreeMap;

    /// A PC in a folder.
    struct Lab {
        dir: PathBuf,
        services: Kept,
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Lab {
        fn new(name: &str) -> Lab {
            let dir =
                std::env::temp_dir().join(format!("vanta-setup-pc-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            for inside in ["menu", "desktop"] {
                std::fs::create_dir_all(dir.join(inside)).unwrap();
            }
            // 0.1.0 was here once.
            let notes = dir.join(OLD_NOTES);
            std::fs::create_dir_all(notes.join("dumps")).unwrap();
            std::fs::write(notes.join("vanta-install.log"), "x").unwrap();
            Lab {
                dir,
                services: Kept::default(),
            }
        }

        fn pc(&self, hive: &RegKey) -> Pc {
            Pc {
                services: Box::new(self.services.clone()),
                hive: hive.open_subkey("").unwrap(),
                menu: Some(self.dir.join("menu")),
                shared_desktop: Some(self.dir.join("desktop")),
                old_notes: Some(self.dir.join(OLD_NOTES)),
                end: |_| Ok(()),
                driver: |_| false,
                old_tasks: || Ok(()),
                all_tasks: || Ok(()),
                guard: |d| std::fs::create_dir_all(d).map_err(|e| e.to_string()),
                effect: || Ok(()),
                // The lab's folders are deep in the person's own.
                fit: |dir, ours, _| options::fit(dir, ours, false),
            }
        }

        fn payload(&self, version: &str) -> Payload {
            let names: Vec<&str> = files::FILES
                .iter()
                .map(|f| f.name)
                .chain([UNINSTALLER])
                .collect();
            let zip = self.dir.join(format!("{version}.zip"));
            Payload::from_file(&crate::payload::made_up(&zip, version, &names)).unwrap()
        }

        fn options(&self) -> Options {
            Options {
                dir: self.dir.join("VANTA"),
                driver: true,
                ..Options::first(None)
            }
        }

        /// Every file under VANTA's folder, the menu and the desktop, with
        /// what is in it (a shortcut's own dates aside: only that it is
        /// there).
        fn all(&self) -> BTreeMap<String, Vec<u8>> {
            fn walk(at: &Path, root: &Path, into: &mut BTreeMap<String, Vec<u8>>) {
                for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
                    let path = e.path();
                    let name = path.strip_prefix(root).unwrap().display().to_string();
                    if path.is_dir() {
                        into.insert(format!("{name}\\"), Vec::new());
                        walk(&path, root, into);
                    } else if name.ends_with(".lnk") {
                        into.insert(name, Vec::new());
                    } else {
                        into.insert(name, std::fs::read(&path).unwrap());
                    }
                }
            }
            let mut all = BTreeMap::new();
            for inside in ["VANTA", "menu", "desktop"] {
                walk(&self.dir.join(inside), &self.dir, &mut all);
            }
            all
        }
    }

    fn values(hive: &RegKey) -> Vec<String> {
        let mut all = Vec::new();
        for path in [KEY, keys::UNINSTALL] {
            if let Ok(key) = hive.open_subkey(path) {
                for (name, value) in key.enum_values().flatten() {
                    all.push(format!("{path} {name} {value:?}"));
                }
            }
        }
        all
    }

    #[test]
    fn vanta_is_put_there_and_taken_off_with_nothing_left() {
        let lab = Lab::new("whole");
        {
            let hive = keys::tests::private(&lab.dir);
            let (pc, o) = (lab.pc(&hive), lab.options());
            let before = lab.all();
            let mut heard = Vec::new();
            let notes = install(&pc, &o, &mut lab.payload("0.2.0"), &mut |s| heard.push(s));
            assert_eq!(notes.unwrap(), [Note::Driver], "the stand-in's failed");
            let mut told = steps(&o);
            assert_eq!(told.pop(), Some(Step::Person), "not this part's");
            assert_eq!(heard, told);
            let all = lab.all();
            for f in files::FILES {
                let name = format!(r"VANTA\{}", f.name.replace('/', r"\"));
                assert_eq!(
                    all.get(&name).map(Vec::as_slice),
                    Some(format!("{} 0.2.0", f.name).as_bytes())
                );
            }
            assert!(all.contains_key(r"VANTA\uninstall.exe"));
            assert!(all.contains_key(r"menu\VANTA.lnk"));
            assert!(!lab.dir.join(OLD_NOTES).exists(), "0.1.0's notes");
            assert!(all
                .keys()
                .all(|k| !k.ends_with(".new") && !k.ends_with(".old")));
            let fps = lab.services.look(FRAMES).unwrap().unwrap();
            assert!(fps.running && fps.command.ends_with("vanta-fps.exe\""));

            assert_eq!(take_off(&pc, &o.dir, true, &mut |_| {}), [""; 0]);
            assert_eq!(lab.all(), before);
            assert!(values(&hive).is_empty());
            assert!(lab.services.0.borrow().is_empty());
        }
    }

    /// 0.1.0 as it is on a PC, then the new one over it: at every place
    /// where it can fail, everything of 0.1.0 is as it was.
    #[test]
    fn a_failed_update_leaves_the_vanta_before_it_whole() {
        let lab = Lab::new("back");
        {
            let hive = keys::tests::private(&lab.dir);
            let (pc, o) = (lab.pc(&hive), lab.options());
            std::fs::create_dir_all(o.dir.join("pawnio")).unwrap();
            for name in [
                "vanta.exe",
                "vanta-dock.exe",
                r"pawnio\a.sys",
                "uninstall.exe",
            ] {
                std::fs::write(o.dir.join(name), "0.1.0").unwrap();
            }
            std::fs::create_dir_all(lab.dir.join(r"menu\VANTA")).unwrap();
            std::fs::write(lab.dir.join(r"menu\VANTA\VANTA.lnk"), "").unwrap();
            std::fs::write(lab.dir.join(r"desktop\VANTA.lnk"), "").unwrap();
            keys::write(&hive, &o, "0.1.0", 0).unwrap();
            for name in [FRAMES, SENSORS] {
                let service = Service {
                    command: format!("\"{}\"", o.dir.join(name).display()),
                    start: 2,
                    running: true,
                };
                lab.services.0.borrow_mut().insert(name.into(), service);
            }
            let whole = (lab.all(), values(&hive), lab.services.0.borrow().clone());

            for (call, step) in [
                ("stop", Step::Stop),
                ("put", Step::Service),
                ("start", Step::Service),
            ] {
                lab.services.1.set(Some(call));
                let failed = install(&pc, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap_err();
                assert_eq!(failed.step, step, "{call}");
                assert_eq!(failed.left, [""; 0], "{call}");
                let now = (lab.all(), values(&hive), lab.services.0.borrow().clone());
                assert_eq!(now, whole, "{call}");
            }
            // And with the last step that can.
            let none = Pc {
                menu: Some(lab.dir.join("not there")),
                ..lab.pc(&hive)
            };
            let failed = install(&none, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap_err();
            assert_eq!(failed.step, Step::Shortcuts);
            assert_eq!(
                failed.back,
                [Back::Registration, Back::Service, Back::Files]
            );
            let now = (lab.all(), values(&hive), lab.services.0.borrow().clone());
            assert_eq!(now, whole);

            // It goes through: nothing of 0.1.0's own is left.
            install(&pc, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap();
            let all = lab.all();
            for gone in [
                r"VANTA\vanta-dock.exe",
                r"VANTA\pawnio\",
                r"menu\VANTA\",
                r"desktop\VANTA.lnk",
            ] {
                assert!(!all.contains_key(gone), "{gone}");
            }
            assert!(!lab.services.0.borrow().contains_key(SENSORS));
        }
    }

    /// The window waited for ever for a thread that was gone, and what it
    /// had done stayed.
    #[test]
    fn a_fault_of_the_installer_is_taken_back_too() {
        let lab = Lab::new("fault");
        {
            let hive = keys::tests::private(&lab.dir);
            let pc = Pc {
                driver: |_| panic!("wrong"),
                ..lab.pc(&hive)
            };
            let before = lab.all();
            let failed =
                install(&pc, &lab.options(), &mut lab.payload("0.2.0"), &mut |_| {}).unwrap_err();
            assert_eq!((failed.step, failed.why.as_str()), (Step::Driver, FAULT));
            assert_eq!(failed.left, [""; 0]);
            assert_eq!(lab.all(), before);
            assert!(values(&hive).is_empty());
            assert!(lab.services.0.borrow().is_empty());
        }
    }

    thread_local! {
        static AT_THE_END: std::cell::RefCell<Option<Kept>> = const { std::cell::RefCell::new(None) };
    }

    /// Ended by force, the frame rate service left its trace session, and
    /// no program on the PC counted frames after that.
    #[test]
    fn the_services_stop_before_anything_is_ended() {
        let lab = Lab::new("close");
        {
            let hive = keys::tests::private(&lab.dir);
            let pc = Pc {
                end: |_| {
                    AT_THE_END.with(|s| {
                        let s = s.borrow();
                        let all = s.as_ref().unwrap().0.borrow();
                        assert!(all.values().all(|s| !s.running), "{all:?}");
                    });
                    Err("still running: vanta.exe".to_owned())
                },
                ..lab.pc(&hive)
            };
            for name in [FRAMES, SENSORS] {
                let service = services::frames(&lab.dir.join(name));
                lab.services.0.borrow_mut().insert(name.into(), service);
            }
            AT_THE_END.set(Some(lab.services.clone()));
            let left = close(&pc, &lab.dir, true);
            assert_eq!(left, ["still running: vanta.exe"]);
            assert_eq!(lab.services.0.borrow().len(), 2, "none is taken off");
        }
    }

    #[test]
    fn a_part_that_is_not_wanted_any_more_goes() {
        let lab = Lab::new("parts");
        {
            let hive = keys::tests::private(&lab.dir);
            let (pc, mut o) = (lab.pc(&hive), lab.options());
            o.driver = false;
            install(&pc, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap();
            assert!(o.dir.join(files::CAPTURE).exists());
            o.capture = false;
            o.microphone = false;
            install(&pc, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap();
            assert!(!o.dir.join(files::CAPTURE).exists());
            assert!(!o.dir.join(files::EFFECT).exists());
        }
    }

    #[test]
    fn a_vanta_for_one_person_touches_no_service() {
        let lab = Lab::new("one");
        {
            let hive = keys::tests::private(&lab.dir);
            let (pc, mut o) = (lab.pc(&hive), lab.options());
            o.everyone = false;
            install(&pc, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap();
            assert!(lab.services.0.borrow().is_empty());
            assert!(!o.dir.join(files::SERVICE).exists());
            assert!(left_out(&o));
            assert!(!steps(&o).contains(&Step::Service));
        }
    }

    #[test]
    fn somebody_else_s_folder_is_refused_before_anything_is_done() {
        let lab = Lab::new("other");
        {
            let hive = keys::tests::private(&lab.dir);
            let (pc, o) = (lab.pc(&hive), lab.options());
            std::fs::create_dir_all(&o.dir).unwrap();
            std::fs::write(o.dir.join("vanta.exe"), "not one we know of").unwrap();
            let before = lab.all();
            let failed = install(&pc, &o, &mut lab.payload("0.2.0"), &mut |_| {}).unwrap_err();
            assert!(failed.back.is_empty());
            assert_eq!(lab.all(), before);
        }
    }

    #[test]
    fn windows_is_put_back_before_vanta_goes() {
        assert_eq!(
            removal(true),
            [Step::Stop, Step::Windows, Step::Away, Step::Person]
        );
        assert!(!removal(false).contains(&Step::Windows));
    }
}
