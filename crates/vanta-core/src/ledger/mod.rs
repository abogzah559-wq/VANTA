//! The change ledger (`01` §7): every change VANTA makes to Windows, with
//! what was there before it, so each can be undone, and all of them at
//! once ("Reset everything", also the uninstaller's).
//!
//! A change names a [`Target`] (a registry value, which is also what a
//! policy and an audio endpoint's FxProperties are; a service's start
//! type; a file; a shortcut's icon; the wallpaper; the taskbar's
//! auto-hide; a tweak's command; whether a scheduled task runs) and the
//! [`Value`] it gets. Changes come
//! in [`Edit`]s, each under a source ("tweak:long_paths_on", "accent"...).
//! [`Ledger::edit`] reads every target first, makes all the changes in one
//! step ([`System::write`]: one administrator prompt for those that need
//! rights), reads each back, and records the edits that read as asked. An
//! edit with a change that does not is put back as it was and reported.
//!
//! Per target the entries form a chain: the first holds what Windows had
//! before VANTA, each next one starts where the one before it ended, the
//! last ends at what Windows has now. Undoing a source takes its entries
//! out of the chains (writing only where the end changes); undoing all
//! writes back each chain's start. So whatever was applied, undone or
//! refused, [`Ledger::undo_all`] returns every target to how it was before
//! VANTA (the property test).
//!
//! The record is `ledger.json` in the app's data folder, versioned and
//! written whole (`settings::write_whole`). With none there yet, 0.1.0's
//! records are read into it once ([`migrate`]).

pub mod migrate;
#[cfg(windows)]
pub mod windows;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

/// The ledger's file in the app's data folder.
pub const FILE: &str = "ledger.json";

/// Held from opening the ledger to its last save, so that two threads of a
/// process never both read it and write it back (the VANTA bar's thread
/// and "What VANTA changed"'s): the second would write the first's
/// changes away. Not re-entrant.
pub fn lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The file format's version.
const VERSION: u32 = 1;

/// A registry root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hive {
    /// The signed-in user's.
    User,
    /// The machine's (administrator).
    Machine,
    /// The default user's, used before sign-in (administrator).
    DefaultUser,
}

impl From<crate::tweaks::Hive> for Hive {
    fn from(h: crate::tweaks::Hive) -> Self {
        match h {
            crate::tweaks::Hive::User => Hive::User,
            crate::tweaks::Hive::Machine => Hive::Machine,
            crate::tweaks::Hive::DefaultUser => Hive::DefaultUser,
        }
    }
}

/// Where a change is made.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Target {
    /// A registry value.
    Registry {
        hive: Hive,
        key: String,
        name: String,
    },
    /// How a service starts.
    Service { name: String },
    /// A file, whole.
    File { path: PathBuf },
    /// A shortcut's icon.
    ShortcutIcon { path: PathBuf },
    /// The desktop picture.
    Wallpaper,
    /// Whether the taskbar hides itself.
    TaskbarAutoHide,
    /// A catalog tweak made by commands: on or off as its check reads.
    TweakCommand { tweak: String },
    /// The active power plan.
    PowerPlan,
    /// The desktop's background as `IDesktopWallpaper` has it: each
    /// screen's picture, the fit, the slideshow.
    Desktop,
    /// Whether the desktop shows the names under its icons (its folder
    /// view's "hide file names" flag, which Windows keeps): a flag, on
    /// when they show.
    IconNames,
    /// Whether a scheduled task, by its path (`\Folder\Name`), runs: a
    /// flag (Device health's Startup, `07` P7).
    Task { path: String },
}

impl Target {
    /// Whether changing it needs administrator rights.
    pub fn needs_rights(&self) -> bool {
        match self {
            Target::Registry { hive, key, .. } => {
                *hive != Hive::User || crate::tweaks::user_policy(key)
            }
            // A task of another account's, or the machine's: the task
            // manager lets only an administrator change it.
            Target::Service { .. }
            | Target::TweakCommand { .. }
            | Target::PowerPlan
            | Target::Task { .. } => true,
            // A shortcut of every user's (their desktop, their Start menu):
            // 0.1.0, which ran with rights, changed those too.
            Target::ShortcutIcon { path } => shared(path),
            Target::File { .. }
            | Target::Wallpaper
            | Target::TaskbarAutoHide
            | Target::Desktop
            | Target::IconNames => false,
        }
    }
}

/// Whether `path` is in a folder of every user's (`%PUBLIC%`,
/// `%ProgramData%`), which only an administrator changes. A path that
/// climbs (`..`) is in none.
pub fn shared(path: &Path) -> bool {
    use std::path::Component;
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    ["PUBLIC", "ProgramData"]
        .into_iter()
        .filter_map(std::env::var_os)
        .filter(|root| !root.is_empty())
        .any(|root| {
            let mut parts = path.components();
            Path::new(&root).components().all(|r| {
                parts
                    .next()
                    .is_some_and(|p| p.as_os_str().eq_ignore_ascii_case(r.as_os_str()))
            })
        })
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Target::Registry { hive, key, name } => {
                let root = match hive {
                    Hive::User => "HKCU",
                    Hive::Machine => "HKLM",
                    Hive::DefaultUser => r"HKU\.DEFAULT",
                };
                write!(f, r"{root}\{key}\{name}")
            }
            Target::Service { name } => write!(f, "service {name}"),
            Target::File { path } => write!(f, "{}", path.display()),
            Target::ShortcutIcon { path } => write!(f, "icon of {}", path.display()),
            Target::Wallpaper => f.write_str("wallpaper"),
            Target::TaskbarAutoHide => f.write_str("taskbar auto-hide"),
            Target::TweakCommand { tweak } => write!(f, "tweak {tweak}"),
            Target::PowerPlan => f.write_str("active power plan"),
            Target::Desktop => f.write_str("desktop background"),
            Target::IconNames => f.write_str("names under the desktop icons"),
            Target::Task { path } => write!(f, "task {path}"),
        }
    }
}

/// What a target holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Value {
    /// Nothing: no value, no file, a shortcut with no icon of its own.
    Missing,
    /// A registry value: its type (`REG_*`) and bytes, exactly.
    Registry { kind: u32, bytes: Vec<u8> },
    /// A service's start type (2 automatic, 3 manual, 4 disabled), and
    /// whether automatic is delayed.
    Start { code: u32, delayed: bool },
    /// A file's bytes.
    Bytes { bytes: Vec<u8> },
    /// A shortcut's icon: its file and index.
    Icon { path: String, index: i32 },
    /// A file's path (the wallpaper).
    Path { path: String },
    /// On or off.
    Flag { on: bool },
    /// A power plan, by its GUID (lowercase).
    Plan { guid: String },
    /// The desktop's background: each screen's picture (by Windows'
    /// monitor id; none while a slideshow runs, whose pictures change),
    /// the fit (`DESKTOP_WALLPAPER_POSITION`), the slideshow, and whether
    /// Windows Spotlight picks the picture (the one it shows now kept).
    Desktop {
        pictures: Vec<(String, String)>,
        fit: u32,
        slideshow: Option<Album>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        spotlight: bool,
    },
}

/// A slideshow: its album's folder, how often it moves on (milliseconds),
/// and whether in a shuffled order.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Album {
    pub folder: String,
    pub tick: u32,
    pub shuffle: bool,
}

/// The picture asked for on screen `id`: a screen that is new since then
/// (another one, or the same at another port) has the first one's.
pub(crate) fn picture_for<'a>(pictures: &'a [(String, String)], id: &str) -> Option<&'a String> {
    let own = pictures.iter().find(|(screen, _)| screen == id);
    own.or(pictures.first()).map(|(_, picture)| picture)
}

impl Value {
    /// Whether this, which a target has now, is what was `asked`. For the
    /// desktop that is so when every screen there is shows what is asked for
    /// it: screens come and go.
    pub fn is(&self, asked: &Value) -> bool {
        let (
            Value::Desktop {
                pictures: now,
                fit,
                slideshow,
                spotlight,
            },
            Value::Desktop {
                pictures,
                fit: its_fit,
                slideshow: album,
                spotlight: on,
            },
        ) = (self, asked)
        else {
            return self == asked;
        };
        (fit, slideshow, spotlight) == (its_fit, album, on)
            && now.is_empty() == pictures.is_empty()
            && now
                .iter()
                .all(|(id, has)| picture_for(pictures, id) == Some(has))
    }

    /// Whether the person has chosen another background since VANTA `made`
    /// this one: no screen shows a picture of it any more. (One screen that
    /// does not is a new one.)
    fn is_their_own(&self, made: &Value) -> bool {
        let (Value::Desktop { pictures: now, .. }, Value::Desktop { pictures, .. }) = (self, made)
        else {
            return false;
        };
        !now.is_empty()
            && !now
                .iter()
                .any(|(_, has)| pictures.iter().any(|(_, picture)| picture == has))
    }

    pub const REG_SZ: u32 = 1;
    pub const REG_BINARY: u32 = 3;
    pub const REG_DWORD: u32 = 4;

    /// A `REG_DWORD`.
    pub fn dword(v: u32) -> Value {
        Value::Registry {
            kind: Self::REG_DWORD,
            bytes: v.to_le_bytes().to_vec(),
        }
    }

    /// A `REG_SZ`, with its ending NUL as Windows stores it.
    pub fn sz(s: &str) -> Value {
        Value::Registry {
            kind: Self::REG_SZ,
            bytes: s
                .encode_utf16()
                .chain(std::iter::once(0))
                .flat_map(u16::to_le_bytes)
                .collect(),
        }
    }

    /// A tweak's value.
    pub fn from_val(v: &crate::tweaks::Val) -> Value {
        match v {
            crate::tweaks::Val::Dword(d) => Value::dword(*d),
            crate::tweaks::Val::Sz(s) => Value::sz(s),
            crate::tweaks::Val::Missing => Value::Missing,
        }
    }

    /// A tweak's service start type.
    pub fn from_start(s: crate::tweaks::Start) -> Value {
        use crate::tweaks::Start;
        let (code, delayed) = match s {
            Start::Auto => (2, false),
            Start::DelayedAuto => (2, true),
            Start::Manual => (3, false),
            Start::Disabled => (4, false),
        };
        Value::Start { code, delayed }
    }

    /// The number of a `REG_DWORD`.
    pub fn as_dword(&self) -> Option<u32> {
        match self {
            Value::Registry { kind, bytes } if *kind == Self::REG_DWORD && bytes.len() == 4 => {
                Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
            }
            _ => None,
        }
    }
}

/// One change: `target` gets `value`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub target: Target,
    pub value: Value,
}

/// One recorded change: `source` made `target` go from `before` to
/// `after`, first at `at` (seconds since 1970).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub source: String,
    pub target: Target,
    pub before: Value,
    pub after: Value,
    pub at: u64,
}

/// What [`Ledger::edit`] is asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Makes `changes` under `source` (a target given twice: the last).
    Apply {
        source: String,
        changes: Vec<Change>,
    },
    /// Takes back everything `source` changed.
    Undo { source: String },
}

impl Edit {
    pub fn source(&self) -> &str {
        match self {
            Edit::Apply { source, .. } | Edit::Undo { source } => source,
        }
    }
}

/// An edit (or part of a reset) that did not happen, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub source: String,
    pub why: String,
}

/// Where changes are made: Windows ([`windows::Windows`]), the app's way
/// with an administrator prompt, or [`Memory`] in the tests.
pub trait System {
    /// What `target` holds now.
    fn read(&self, target: &Target) -> Result<Value, String>;
    /// Makes `changes` in order, as one step; per change, why it was not
    /// made (`None`: made).
    fn write(&mut self, changes: &[Change]) -> Vec<Option<String>>;
    /// Whether what `change` would be put back in, or to, is not there any
    /// more (a shortcut deleted, a program's service gone with it): there is
    /// nothing to undo. Not for one that only cannot be read now.
    fn gone(&self, _change: &Change) -> bool {
        false
    }
}

/// The ledger (see the module).
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    /// Its file; none: kept in memory only (tests).
    path: Option<PathBuf>,
    entries: Vec<Entry>,
}

#[derive(Serialize, Deserialize)]
struct Doc {
    version: u32,
    entries: Vec<Entry>,
}

impl Ledger {
    /// The ledger kept in `dir`. With none there yet, 0.1.0's records are
    /// read into it (Windows read through `sys`) and it is saved. A file
    /// that cannot be read, or is newer, is an error: it is never
    /// replaced.
    pub fn open(dir: &Path, sys: &dyn System) -> Result<Ledger, String> {
        let path = dir.join(FILE);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let doc: Doc =
                    serde_json::from_slice(&bytes).map_err(|e| format!("{FILE}: {e}"))?;
                if doc.version > VERSION {
                    return Err(format!("{FILE}: version {} is newer", doc.version));
                }
                Ok(Ledger {
                    path: Some(path),
                    entries: doc.entries,
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let ledger = Ledger {
                    path: Some(path),
                    entries: migrate::from_010(dir, sys)?,
                };
                ledger.save()?;
                Ok(ledger)
            }
            Err(e) => Err(format!("{FILE}: {e}")),
        }
    }

    /// The sources recorded in `dir`'s ledger, read only (none when there
    /// is no ledger yet, or it cannot be read): what is on now, for the
    /// conflicts table.
    pub fn sources_in(dir: &Path) -> Vec<String> {
        let Ok(bytes) = std::fs::read(dir.join(FILE)) else {
            return Vec::new();
        };
        let Ok(doc) = serde_json::from_slice::<Doc>(&bytes) else {
            return Vec::new();
        };
        let ledger = Ledger {
            path: None,
            entries: doc.entries,
        };
        ledger.sources().into_iter().map(str::to_owned).collect()
    }

    /// An empty ledger kept in memory only.
    pub fn in_memory() -> Ledger {
        Ledger::default()
    }

    /// Every entry, oldest first.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The sources with something recorded, in the order they first
    /// changed something.
    pub fn sources(&self) -> Vec<&str> {
        let mut seen: Vec<&str> = Vec::new();
        for e in &self.entries {
            if !seen.contains(&e.source.as_str()) {
                seen.push(&e.source);
            }
        }
        seen
    }

    /// Whether `source` has something recorded.
    pub fn has(&self, source: &str) -> bool {
        self.entries.iter().any(|e| e.source == source)
    }

    /// Lets go of what `source` changed in `target`, which stays as it is:
    /// somebody else wrote there since, and what was there before VANTA must
    /// not come back over it. Another source's change of the same target
    /// keeps its own start. Saved with the next edit.
    pub fn forget(&mut self, source: &str, target: &Target) {
        self.entries
            .retain(|e| !(e.source == source && e.target == *target));
    }

    /// Makes `changes` under `source` (see [`Ledger::edit`]).
    pub fn apply(
        &mut self,
        sys: &mut dyn System,
        source: &str,
        changes: Vec<Change>,
    ) -> Result<(), Failure> {
        let edit = Edit::Apply {
            source: source.to_owned(),
            changes,
        };
        self.edit(sys, &[edit])
            .into_iter()
            .next()
            .map_or(Ok(()), Err)
    }

    /// Takes back what `source` changed (see [`Ledger::edit`]).
    pub fn undo(&mut self, sys: &mut dyn System, source: &str) -> Result<(), Failure> {
        let edit = Edit::Undo {
            source: source.to_owned(),
        };
        self.edit(sys, &[edit])
            .into_iter()
            .next()
            .map_or(Ok(()), Err)
    }

    /// Makes `edits` in one step (see the module). Each target is touched
    /// by one edit of a step at most (an apply touches its targets, an undo
    /// every target its source changed): an edit of a source or a target
    /// an earlier edit of the step has is refused. Returns what did not
    /// happen; the ledger is saved.
    pub fn edit(&mut self, sys: &mut dyn System, edits: &[Edit]) -> Vec<Failure> {
        let mut failures = Vec::new();
        // Per edit: its writes, each with what the target held first.
        let mut plans: Vec<Option<Vec<(Change, Value)>>> = Vec::new();
        let mut touched: Vec<Target> = Vec::new();
        for (i, e) in edits.iter().enumerate() {
            let twice = edits[..i].iter().any(|d| d.source() == e.source());
            let touches = self.touches(e);
            let plan = self.plan(e).and_then(|changes| {
                if twice || touches.iter().any(|t| touched.contains(t)) {
                    return Err("changed twice in one step".to_owned());
                }
                let undoes = matches!(e, Edit::Undo { .. });
                changes
                    .into_iter()
                    .filter(|c| !(undoes && self.is_over(sys, c)))
                    .map(|c| match sys.read(&c.target) {
                        Ok(was) => Ok((c, was)),
                        Err(why) => Err(format!("{}: {why}", c.target)),
                    })
                    .collect::<Result<Vec<_>, _>>()
            });
            match plan {
                Ok(p) => {
                    touched.extend(touches);
                    plans.push(Some(p));
                }
                Err(why) => {
                    failures.push(Failure {
                        source: e.source().to_owned(),
                        why,
                    });
                    plans.push(None);
                }
            }
        }
        // Written down before Windows is touched: should VANTA end meanwhile
        // (a crash, the power, while the administrator prompt waits), or the
        // file not be written afterwards, what was there is known.
        let mut planned = self.clone();
        for (e, plan) in edits.iter().zip(&plans) {
            if let (Edit::Apply { source, .. }, Some(plan)) = (e, plan) {
                for (c, was) in plan {
                    planned.expect(source, c, was);
                }
            }
        }
        if planned.entries != self.entries {
            if let Err(why) = planned.save() {
                for (e, plan) in edits.iter().zip(&plans) {
                    if plan.is_some() {
                        failures.push(Failure {
                            source: e.source().to_owned(),
                            why: why.clone(),
                        });
                    }
                }
                return failures;
            }
        }
        let all: Vec<Change> = plans
            .iter()
            .flatten()
            .flat_map(|p| p.iter().map(|(c, _)| c.clone()))
            .collect();
        let mut errors = if all.is_empty() {
            Vec::new()
        } else {
            sys.write(&all)
        }
        .into_iter();
        // What was made of an edit that failed: its changes, and what each
        // target held.
        let mut back: Vec<(&Edit, &Change, &Value)> = Vec::new();
        for (e, plan) in edits.iter().zip(&plans) {
            let Some(plan) = plan else {
                continue;
            };
            let mut why = None;
            let mut now = Vec::with_capacity(plan.len());
            for (c, _) in plan {
                let error = errors.next().flatten();
                let read = sys.read(&c.target);
                if why.is_none() {
                    why = match (&read, error) {
                        (Ok(v), _) if v.is(&c.value) => None,
                        (_, Some(error)) => Some(error),
                        (Ok(v), None) => Some(format!("{} reads back as {v:?}", c.target)),
                        (Err(read), None) => Some(format!("{}: {read}", c.target)),
                    };
                }
                now.push(read.ok());
            }
            match why {
                None => self.record(e, plan),
                Some(why) => {
                    failures.push(Failure {
                        source: e.source().to_owned(),
                        why,
                    });
                    for ((c, was), now) in plan.iter().zip(now).rev() {
                        if !now.is_some_and(|now| now.is(was)) {
                            back.push((e, c, was));
                        }
                    }
                }
            }
        }
        if !back.is_empty() {
            let changes = back.iter().map(|(_, c, was)| Change {
                target: c.target.clone(),
                value: (*was).clone(),
            });
            let errors = sys.write(&changes.collect::<Vec<_>>());
            for ((e, c, was), error) in back.into_iter().zip(errors) {
                let now = sys.read(&c.target);
                if !now.as_ref().is_ok_and(|now| now.is(was)) {
                    // It stays changed: what it held is not forgotten.
                    if let Edit::Apply { source, .. } = e {
                        let made = Change {
                            target: c.target.clone(),
                            value: now.unwrap_or_else(|_| c.value.clone()),
                        };
                        self.expect(source, &made, was);
                    }
                    failures.push(Failure {
                        source: e.source().to_owned(),
                        why: format!(
                            "{} could not be put back: {}",
                            c.target,
                            error.unwrap_or_else(|| "it reads otherwise".to_owned())
                        ),
                    });
                }
            }
        }
        if let Err(why) = self.save() {
            failures.push(Failure {
                source: FILE.to_owned(),
                why,
            });
        }
        failures
    }

    /// Takes back everything: each target gets what it held before VANTA,
    /// the newest first. A target that does not read so keeps its entries
    /// and is reported. The ledger is saved.
    pub fn undo_all(&mut self, sys: &mut dyn System) -> Vec<Failure> {
        // Per target, the start of its chain and the source that began it.
        let mut starts: Vec<(Target, Value, String)> = Vec::new();
        for e in &self.entries {
            if !starts.iter().any(|(t, _, _)| *t == e.target) {
                starts.push((e.target.clone(), e.before.clone(), e.source.clone()));
            }
        }
        starts.reverse();
        starts.retain(|(target, value, _)| {
            let over = self.is_over(
                sys,
                &Change {
                    target: target.clone(),
                    value: value.clone(),
                },
            );
            if over {
                self.entries.retain(|e| e.target != *target);
            }
            !over
        });
        let changes: Vec<Change> = starts
            .iter()
            .map(|(target, value, _)| Change {
                target: target.clone(),
                value: value.clone(),
            })
            .collect();
        let errors = if changes.is_empty() {
            Vec::new()
        } else {
            sys.write(&changes)
        };
        let mut failures = Vec::new();
        for ((target, value, source), error) in starts.into_iter().zip(errors) {
            match sys.read(&target) {
                Ok(v) if v.is(&value) => self.entries.retain(|e| e.target != target),
                read => failures.push(Failure {
                    source,
                    why: match (error, read) {
                        (Some(error), _) => error,
                        (None, Ok(v)) => format!("{target} reads back as {v:?}"),
                        (None, Err(e)) => format!("{target}: {e}"),
                    },
                }),
            }
        }
        if let Err(why) = self.save() {
            failures.push(Failure {
                source: FILE.to_owned(),
                why,
            });
        }
        failures
    }

    /// Whether there is nothing for `change` to put back: its target is not
    /// there any more, or the person has chosen a background since, which is
    /// not taken from them for the one before.
    fn is_over(&self, sys: &dyn System, change: &Change) -> bool {
        if sys.gone(change) {
            return true;
        }
        let last = self.entries.iter().rfind(|e| e.target == change.target);
        change.target == Target::Desktop
            && last.is_some_and(|last| {
                let now = sys.read(&change.target);
                now.is_ok_and(|now| now.is_their_own(&last.after))
            })
    }

    /// The targets `edit` touches.
    fn touches(&self, edit: &Edit) -> Vec<Target> {
        match edit {
            Edit::Apply { changes, .. } => changes.iter().map(|c| c.target.clone()).collect(),
            Edit::Undo { source } => self
                .entries
                .iter()
                .filter(|e| e.source == *source)
                .map(|e| e.target.clone())
                .collect(),
        }
    }

    /// The writes `edit` needs.
    fn plan(&self, edit: &Edit) -> Result<Vec<Change>, String> {
        match edit {
            Edit::Apply { changes, .. } => {
                // A target given twice: its last value.
                let mut last: Vec<Change> = Vec::new();
                for c in changes {
                    last.retain(|l| l.target != c.target);
                    last.push(c.clone());
                }
                Ok(last)
            }
            Edit::Undo { source } => {
                let mut writes = Vec::new();
                for (target, chain) in self.chains() {
                    let Some(last) = chain.last() else {
                        continue;
                    };
                    if last.source != *source {
                        continue;
                    }
                    // The chain without the source's entries ends where
                    // the last other one ends, or where it started.
                    let end = chain
                        .iter()
                        .rev()
                        .find(|e| e.source != *source)
                        .map_or(&chain[0].before, |e| &e.after);
                    writes.push(Change {
                        target: target.clone(),
                        value: end.clone(),
                    });
                }
                Ok(writes)
            }
        }
    }

    /// Records that `source` makes, or has made, the change `c` of what held
    /// `was`, and lets go of nothing.
    fn expect(&mut self, source: &str, c: &Change, was: &Value) {
        let last = self.entries.iter_mut().rfind(|e| e.target == c.target);
        match last {
            Some(e) if e.source == source => e.after = c.value.clone(),
            _ if *was == c.value => {}
            _ => self.entries.push(Entry {
                source: source.to_owned(),
                target: c.target.clone(),
                before: was.clone(),
                after: c.value.clone(),
                at: seconds(),
            }),
        }
    }

    /// Records a made edit: an apply extends the targets' chains (or moves
    /// the end of the source's own last link), an undo takes the source's
    /// entries out and joins the chains again.
    fn record(&mut self, edit: &Edit, plan: &[(Change, Value)]) {
        match edit {
            Edit::Apply { source, .. } => {
                let at = seconds();
                for (c, was) in plan {
                    let last = self.entries.iter().rposition(|e| e.target == c.target);
                    // What another source made so is a link of this one
                    // too: that one's undo must not take it from under
                    // this one.
                    let shared = |upto: usize| {
                        self.entries[..upto]
                            .iter()
                            .rev()
                            .find(|e| e.target == c.target)
                            .is_some_and(|e| e.source != *source && e.after == c.value)
                    };
                    match last {
                        Some(i) if self.entries[i].source == *source => {
                            if self.entries[i].before == c.value && !shared(i) {
                                self.entries.remove(i);
                            } else {
                                self.entries[i].after = c.value.clone();
                            }
                        }
                        _ if *was == c.value && !shared(self.entries.len()) => {}
                        _ => self.entries.push(Entry {
                            source: source.clone(),
                            target: c.target.clone(),
                            before: was.clone(),
                            after: c.value.clone(),
                            at,
                        }),
                    }
                }
            }
            Edit::Undo { source } => {
                let mut targets: Vec<Target> = Vec::new();
                for e in self.entries.iter().filter(|e| e.source == *source) {
                    if !targets.contains(&e.target) {
                        targets.push(e.target.clone());
                    }
                }
                for target in targets {
                    // The links left, each from where the one before ends.
                    let links: Vec<usize> = (0..self.entries.len())
                        .filter(|&i| self.entries[i].target == target)
                        .collect();
                    let mut end = self.entries[links[0]].before.clone();
                    for i in links {
                        if self.entries[i].source != *source {
                            self.entries[i].before = end;
                            end = self.entries[i].after.clone();
                        }
                    }
                }
                self.entries.retain(|e| e.source != *source);
            }
        }
    }

    /// Each target's entries, oldest first.
    fn chains(&self) -> BTreeMap<&Target, Vec<&Entry>> {
        let mut chains: BTreeMap<&Target, Vec<&Entry>> = BTreeMap::new();
        for e in &self.entries {
            chains.entry(&e.target).or_default().push(e);
        }
        chains
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{FILE}: {e}"))?;
        }
        let doc = Doc {
            version: VERSION,
            entries: self.entries.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| format!("{FILE}: {e}"))?;
        crate::settings::write_whole(path, bytes).map_err(|e| format!("{FILE}: {e}"))
    }
}

/// The source of catalog tweak `id`'s changes.
pub fn tweak_source(id: &str) -> String {
    format!("tweak:{id}")
}

/// Where a tweak's operation changes Windows (`t`: the tweak, for a
/// command).
pub fn tweak_target(t: &crate::tweaks::Tweak, op: &crate::tweaks::Op) -> Target {
    use crate::tweaks::Op;
    match op.made() {
        Op::Reg {
            hive, path, name, ..
        } => Target::Registry {
            hive: (*hive).into(),
            key: (*path).to_owned(),
            name: (*name).to_owned(),
        },
        Op::Service { name, .. } => Target::Service {
            name: (*name).to_owned(),
        },
        Op::Cmd { .. } => Target::TweakCommand {
            tweak: t.id.to_owned(),
        },
        Op::Plan { .. } => Target::PowerPlan,
        Op::Dropped(_) => unreachable!("made() is never a dropped one"),
    }
}

/// The changes that turn tweak `t` on, or off to its own "off" (none for
/// an operation it no longer makes).
pub fn tweak_changes(t: &crate::tweaks::Tweak, on: bool) -> Vec<Change> {
    use crate::tweaks::Op;
    t.ops
        .iter()
        .filter(|op| !matches!(op, Op::Dropped(_)))
        .map(|op| Change {
            target: tweak_target(t, op),
            value: match op {
                Op::Reg { on: v, off, .. } => Value::from_val(if on { v } else { off }),
                Op::Service { on: s, off, .. } => Value::from_start(if on { *s } else { *off }),
                Op::Cmd { .. } => Value::Flag { on },
                Op::Plan { on: plan } => Value::Plan {
                    guid: (if on { *plan } else { crate::tweaks::BALANCED }).to_owned(),
                },
                Op::Dropped(_) => unreachable!("left out above"),
            },
        })
        .collect()
}

/// The time now, seconds since 1970.
fn seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A system in memory, for tests: what each target holds (none listed:
/// [`Value::Missing`]), the targets whose writes are refused, and the
/// targets that take a write of a path but hold nothing after it.
#[derive(Debug, Clone, Default)]
pub struct Memory {
    pub state: BTreeMap<Target, Value>,
    pub refused: Vec<Target>,
    /// Take a write of a [`Value::Path`] but read back
    /// [`Value::Missing`]: a change that does not read back.
    pub lost: Vec<Target>,
    /// How many times [`System::write`] was called.
    pub steps: usize,
    /// Deleted: they take no write and have nothing to put back.
    pub deleted: Vec<Target>,
}

impl Memory {
    /// What `target` holds.
    pub fn get(&self, target: &Target) -> Value {
        self.state.get(target).cloned().unwrap_or(Value::Missing)
    }
}

impl System for Memory {
    fn read(&self, target: &Target) -> Result<Value, String> {
        if self.deleted.contains(target) {
            return Err("not there".to_owned());
        }
        Ok(self.get(target))
    }

    fn gone(&self, change: &Change) -> bool {
        self.deleted.contains(&change.target)
    }

    fn write(&mut self, changes: &[Change]) -> Vec<Option<String>> {
        self.steps += 1;
        changes
            .iter()
            .map(|c| {
                if self.refused.contains(&c.target) || self.deleted.contains(&c.target) {
                    return Some(format!("{}: refused", c.target));
                }
                let value =
                    if self.lost.contains(&c.target) && matches!(c.value, Value::Path { .. }) {
                        Value::Missing
                    } else {
                        c.value.clone()
                    };
                self.state.insert(c.target.clone(), value);
                None
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
