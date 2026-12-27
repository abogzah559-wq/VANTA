//! VANTA's own updates (`07` P8): the releases of its public repository,
//! looked at once a day and never while a game is in front.
//!
//! The look, the download and their checks (a signed manifest, the
//! installer's sum) are 0.1.0's ([`crate::update_check`]); so is what a
//! daily look does with a newer version: it downloads and checks it, then
//! says so. It does that once for a version: after that General offers it,
//! and nothing is downloaded until the user asks.
//!
//! The daily look waits on one absolute time ([`super::later`]): a day
//! after the last one, and ten minutes after VANTA starts when that has
//! passed. With a game in front, or one that comes while it downloads, it
//! stops and is tried again [`GAME_WAIT`] later. A toast the quiet rules
//! (`07` P6) hold is tried again [`TOLD_LATER`] later.
//!
//! Everything here runs on threads of its own; what changed reaches the
//! app's thread through [`arrived`].

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use vanta_core::alerts::Level;
use vanta_core::settings::{Settings, UpdateChannel};
use vanta_ui::icon::Icon;
use vanta_ui::ui::Ui;
use vanta_ui::widgets::toast::Message;
use windows::core::Result as WinResult;

use super::later::{now, Wait};
use crate::i18n::{tr, trf};
use crate::update_check::{self, CheckResult, UpdateInfo, VerifiedInstaller, APP_VERSION};

/// The installer starts the VANTA it installed with this and its version.
pub const JUST_UPDATED: &str = "--just-updated=";

/// How often the releases are looked at, seconds.
pub const EVERY: i64 = 24 * 3600;
/// How long after VANTA starts a look that is due waits, seconds: away
/// from the sign-in.
pub const AFTER_START: i64 = 10 * 60;
/// How long a look waits for a game to leave, seconds (0.1.0's).
pub const GAME_WAIT: i64 = 600;
/// How long the toast waits when the quiet rules hold it, seconds.
pub const TOLD_LATER: i64 = 3600;

/// What the downloads tell at most this often.
const PROGRESS: Duration = Duration::from_millis(100);

/// What was found, beside the settings.
const FILE: &str = "updates.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Stored {
    version: u8,
    /// When the releases were last asked for, seconds since 1970, whatever
    /// came of it.
    checked: Option<i64>,
    /// When GitHub last answered.
    answered: Option<i64>,
    /// The newest version seen, while it is newer than this one.
    found: Option<String>,
    /// The version the user was told of.
    told: Option<String>,
}

/// A newer version, downloaded and checked.
#[derive(Clone)]
pub struct Ready {
    pub version: String,
    pub notes: String,
    /// None: a stand-in's.
    installer: Option<Arc<VerifiedInstaller>>,
}

/// Why a look or a download came to nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// The releases could not be read.
    Look,
    /// The installer did not come.
    Download,
    /// What came is not VANTA's: not signed, or another file.
    Refused,
}

/// Where an update stands.
#[derive(Clone, Default)]
pub enum Status {
    /// Nothing in this run: [`found`] says what an earlier one saw.
    #[default]
    Idle,
    Looking,
    Downloading {
        version: String,
        done: u64,
        /// 0: not said.
        total: u64,
    },
    Ready(Ready),
    UpToDate,
    Failed(Failure),
}

/// Starts the installer of a version.
type Install = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;
type Look = Arc<dyn Fn(UpdateChannel) -> Result<CheckResult, String> + Send + Sync>;
/// `(what, progress)`: progress says whether to go on.
type Fetch = Arc<
    dyn Fn(&UpdateInfo, &dyn Fn(u64, u64) -> bool) -> Result<Option<VerifiedInstaller>, String>
        + Send
        + Sync,
>;

/// What stands in for the network, the game in front and the installer in
/// tests.
#[derive(Clone)]
pub struct Fakes {
    pub look: Look,
    pub fetch: Fetch,
    pub game: Arc<dyn Fn() -> bool + Send + Sync>,
    pub install: Install,
    /// Opens a page in the browser.
    pub page: Arc<dyn Fn(&str) + Send + Sync>,
}

static FAKES: Mutex<Option<Fakes>> = Mutex::new(None);
static STATUS: Mutex<Status> = Mutex::new(Status::Idle);
/// A look or a download runs.
static BUSY: AtomicBool = AtomicBool::new(false);
/// The user asked for the one that runs, at its start or since; and what it
/// came to is said. Both are changed with [`STATUS`] locked.
static ASKED: AtomicBool = AtomicBool::new(false);
static OVER: AtomicBool = AtomicBool::new(false);
/// Windows' question about the installer is open.
static ASKING: AtomicBool = AtomicBool::new(false);
/// When a look put off, or a toast held back, is tried again (0: none).
static HELD: AtomicI64 = AtomicI64::new(0);
/// The daily look, while it is on.
static WAIT: Mutex<Option<Wait>> = Mutex::new(None);
/// A version was made ready by the daily look: it is told of.
static TELL: AtomicBool = AtomicBool::new(false);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tests: stand-ins (none: the real ones), and everything as at a start.
pub fn use_fakes(fakes: Option<Fakes>) {
    *lock(&FAKES) = fakes;
    *lock(&STATUS) = Status::Idle;
    ASKED.store(false, Ordering::Relaxed);
    OVER.store(false, Ordering::Relaxed);
    HELD.store(0, Ordering::Relaxed);
    TELL.store(false, Ordering::Relaxed);
}

fn fakes() -> Option<Fakes> {
    lock(&FAKES).clone()
}

fn settings() -> Settings {
    vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

fn stored() -> Stored {
    vanta_core::paths::data_dir()
        .and_then(|dir| std::fs::read(dir.join(FILE)).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn store(change: impl FnOnce(&mut Stored)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = stored();
    change(&mut s);
    s.version = 1;
    let written = serde_json::to_vec_pretty(&s)
        .map_err(std::io::Error::other)
        .and_then(|bytes| vanta_core::settings::write_whole(dir.join(FILE), bytes));
    if let Err(e) = written {
        crate::log::error("updates", &e);
    }
}

/// Where an update stands now.
pub fn status() -> Status {
    lock(&STATUS).clone()
}

/// When the releases were last seen, seconds since 1970: a look GitHub did
/// not answer says nothing of them.
pub fn checked() -> Option<i64> {
    stored().answered
}

/// The newer version an earlier look saw, when this one is older still.
pub fn found() -> Option<String> {
    stored()
        .found
        .filter(|v| update_check::is_newer(v, APP_VERSION))
}

/// When the next look is, from `now`: a day after the last one, and never
/// within [`AFTER_START`]. A last look in the future (the clock was set
/// back) counts as now.
fn due(checked: Option<i64>, now: i64) -> i64 {
    let after = now + AFTER_START;
    checked.map_or(after, |at| (at.min(now) + EVERY).max(after))
}

/// Why a look or a download failed, from [`crate::update_check`]'s words.
fn failure(error: &str, downloading: bool) -> Failure {
    let refused = error.starts_with("Update refused")
        || error.starts_with("The update manifest")
        || error.starts_with("No installer checksum")
        || error.starts_with("No windows-x86_64");
    match (refused, downloading) {
        (true, _) => Failure::Refused,
        (false, true) => Failure::Download,
        (false, false) => Failure::Look,
    }
}

/// How a run ended.
#[derive(Debug, PartialEq, Eq)]
enum Ended {
    /// Another one runs.
    Busy,
    /// Done, whatever came of it.
    Done,
    /// A newer version is ready.
    Ready,
    /// A game came: tried again later.
    Game,
}

/// Frees [`BUSY`], also when the run panics.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

fn game_in_front() -> bool {
    match fakes() {
        Some(f) => (f.game)(),
        None => super::mouse::game_in_front(),
    }
}

fn look(channel: UpdateChannel) -> Result<CheckResult, String> {
    match fakes() {
        Some(f) => (f.look)(channel),
        None => update_check::check(channel),
    }
}

fn fetch(
    info: &UpdateInfo,
    progress: &dyn Fn(u64, u64) -> bool,
) -> Result<Option<VerifiedInstaller>, String> {
    match fakes() {
        Some(f) => (f.fetch)(info, progress),
        None => update_check::download(info, progress).map(Some),
    }
}

/// The user asks while the daily look runs, which shows nothing: from now
/// on it does, as if they had started it.
fn join(post: &dyn Fn()) {
    {
        let mut now = lock(&STATUS);
        if OVER.load(Ordering::Relaxed) {
            return;
        }
        ASKED.store(true, Ordering::Relaxed);
        if !matches!(*now, Status::Downloading { .. }) {
            *now = Status::Looking;
        }
    }
    post();
}

/// Looks at the releases, and downloads a newer version. `asked`: the user
/// asked for it (or does meanwhile, [`join`]); otherwise it gives way to a
/// game, says nothing of a look that failed, and leaves a version the user
/// was told of alone.
fn run(asked: bool, post: &dyn Fn()) -> Ended {
    if BUSY.swap(true, Ordering::AcqRel) {
        if asked {
            join(post);
        }
        return Ended::Busy;
    }
    let _running = Running;
    let before = {
        let mut now = lock(&STATUS);
        ASKED.store(asked, Ordering::Relaxed);
        OVER.store(false, Ordering::Relaxed);
        let before = now.clone();
        if asked {
            *now = Status::Looking;
        }
        before
    };
    if asked {
        post();
    }
    let asked = || ASKED.load(Ordering::Relaxed);
    let set = |s: Status| {
        *lock(&STATUS) = s;
        post();
    };
    // What the run came to.
    let over = |s: Status| {
        {
            let mut now = lock(&STATUS);
            OVER.store(true, Ordering::Relaxed);
            *now = s;
        }
        post();
    };
    // Counted before the answer: a look that fails is not tried again at
    // every start either.
    store(|s| s.checked = Some(now()));
    let info = match look(settings().update_channel) {
        Ok(CheckResult::UpdateAvailable(info)) => info,
        Ok(CheckResult::UpToDate) => {
            store(|s| {
                s.found = None;
                s.answered = Some(now());
            });
            over(Status::UpToDate);
            return Ended::Done;
        }
        Err(e) => {
            crate::log::error("updates", &e);
            let shows = {
                let mut now = lock(&STATUS);
                OVER.store(true, Ordering::Relaxed);
                if asked() {
                    *now = Status::Failed(failure(&e, false));
                }
                asked()
            };
            if shows {
                post();
            }
            return Ended::Done;
        }
    };
    store(|s| {
        s.found = Some(info.version.clone());
        s.answered = Some(now());
    });
    // Ready already, in this run.
    if let Status::Ready(r) = &before {
        if r.version == info.version {
            over(before);
            return Ended::Done;
        }
    }
    if !asked() && stored().told.as_deref() == Some(info.version.as_str()) {
        over(Status::Idle);
        return Ended::Done;
    }
    if !asked() && game_in_front() {
        over(Status::Idle);
        return Ended::Game;
    }
    let version = info.version.clone();
    set(Status::Downloading {
        version: version.clone(),
        done: 0,
        total: 0,
    });
    let said = Mutex::new(Instant::now());
    let watched = Mutex::new(Instant::now());
    let game = AtomicBool::new(false);
    let progress = |done: u64, total: u64| {
        if !asked() && lock(&watched).elapsed() >= Duration::from_secs(1) {
            *lock(&watched) = Instant::now();
            if game_in_front() {
                game.store(true, Ordering::Relaxed);
                return false;
            }
        }
        if lock(&said).elapsed() >= PROGRESS || (total > 0 && done == total) {
            *lock(&said) = Instant::now();
            set(Status::Downloading {
                version: version.clone(),
                done,
                total,
            });
        }
        true
    };
    match fetch(&info, &progress) {
        Ok(installer) => {
            over(Status::Ready(Ready {
                version: info.version,
                notes: info.notes,
                installer: installer.map(Arc::new),
            }));
            Ended::Ready
        }
        Err(_) if game.load(Ordering::Relaxed) => {
            over(Status::Idle);
            Ended::Game
        }
        Err(e) => {
            crate::log::error("updates", &e);
            over(Status::Failed(failure(&e, true)));
            Ended::Done
        }
    }
}

/// The daily look's time has come (public for the tests, which do not wait
/// a day).
pub fn come(post: &dyn Fn()) {
    let held = HELD.swap(0, Ordering::Relaxed) != 0;
    if game_in_front() {
        HELD.store(now() + GAME_WAIT, Ordering::Relaxed);
        return;
    }
    // Only the toast was held back.
    if held && TELL.load(Ordering::Relaxed) {
        post();
        return;
    }
    match run(false, post) {
        // The user asked meanwhile: they are looking at it.
        Ended::Ready if ASKED.load(Ordering::Relaxed) => told(),
        Ended::Ready => {
            TELL.store(true, Ordering::Relaxed);
            post();
        }
        Ended::Game => HELD.store(now() + GAME_WAIT, Ordering::Relaxed),
        Ended::Busy | Ended::Done => {}
    }
}

/// When the wait ends next.
fn next() -> i64 {
    match HELD.load(Ordering::Relaxed) {
        0 => due(stored().checked, now()),
        at => at,
    }
}

/// Looks once a day while the setting is on; `post` wakes the app's thread
/// ([`arrived`]).
pub fn follow(post: impl Fn() + Send + 'static) {
    let wait = settings()
        .update_checks
        .then(|| Wait::start("vanta-updates", next, move || come(&post)))
        .flatten();
    *lock(&WAIT) = wait;
}

/// Whether a daily look is waited for (tests).
pub fn waiting() -> bool {
    lock(&WAIT).is_some()
}

/// Looks no more (VANTA ends).
pub fn stop() {
    lock(&WAIT).take();
}

/// The user asked: looks now, on a thread of its own. `post` as in
/// [`follow`].
pub fn look_now(post: impl Fn() + Send + 'static) {
    let started = std::thread::Builder::new()
        .name("vanta-update-now".into())
        .spawn(move || {
            if run(true, &post) == Ended::Ready {
                // They are looking at it.
                TELL.store(false, Ordering::Relaxed);
                told();
            }
        });
    if let Err(e) = started {
        crate::log::error("updates", &e);
    }
}

/// The user knows of the version that is ready.
fn told() {
    if let Status::Ready(r) = status() {
        store(|s| s.told = Some(r.version));
    }
}

/// Starts the installer of the version that is ready: Windows asks the
/// user; it closes VANTA and starts the new one. After a no to Windows'
/// question this VANTA runs on. On a thread of its own, as the file is
/// checked once more first; `done` gets whether it did not start.
pub fn install(done: impl FnOnce(bool) + Send + 'static) {
    let Status::Ready(ready) = status() else {
        return;
    };
    // Pressed again meanwhile: one question is enough.
    if ASKING.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = std::thread::Builder::new()
        .name("vanta-install".into())
        .spawn(move || {
            struct Asked;
            impl Drop for Asked {
                fn drop(&mut self) {
                    ASKING.store(false, Ordering::Release);
                }
            }
            let asked = Asked;
            let result = match (fakes(), &ready.installer) {
                (Some(f), _) => (f.install)(&ready.version),
                (None, Some(i)) => update_check::launch_installer(i),
                (None, None) => Err("no installer".into()),
            };
            if let Err(e) = &result {
                crate::log::error("updates", e);
            }
            drop(asked);
            done(result.is_err());
        });
    if let Err(e) = started {
        ASKING.store(false, Ordering::Release);
        crate::log::error("updates", &e);
    }
}

/// The toast's words for `version`.
pub fn message(version: &str) -> Message {
    Message::new(
        Icon::CircleCheck,
        trf("VANTA {} is ready", &[&version]),
        tr("Install it when it suits you.").to_owned(),
    )
    .action(tr("Show update"))
}

/// Something changed, on the app's thread: the version the daily look made
/// ready is told of with `ui` (made only then), or later when the quiet
/// rules hold it. True when the toast showed.
pub fn arrived(ui: &dyn Fn() -> WinResult<std::rc::Rc<Ui>>) -> WinResult<bool> {
    if !TELL.load(Ordering::Relaxed) || HELD.load(Ordering::Relaxed) != 0 {
        return Ok(false);
    }
    let Status::Ready(ready) = status() else {
        TELL.store(false, Ordering::Relaxed);
        return Ok(false);
    };
    let s = settings();
    if !s.notifications {
        // Its General page still says it.
        TELL.store(false, Ordering::Relaxed);
        told();
        return Ok(false);
    }
    if vanta_core::alerts::quiet(&s, &super::alert_watch::now(), Level::Warning).is_some() {
        HELD.store(now() + TOLD_LATER, Ordering::Relaxed);
        // The wait asked for its next time before this was known.
        if let Some(app) = super::App::running() {
            app.follow_updates();
        }
        return Ok(false);
    }
    TELL.store(false, Ordering::Relaxed);
    told();
    super::toasts::show_with(&ui()?, message(&ready.version), || {
        if let Some(app) = super::App::running() {
            if let Err(e) = app.show_updates() {
                crate::log::error("updates", &e);
            }
        }
    })?;
    Ok(true)
}

/// Whether the installer started this VANTA after an update.
pub fn just_updated(args: &[String]) -> bool {
    args.iter().any(|a| {
        a.strip_prefix(JUST_UPDATED)
            .is_some_and(|version| !version.is_empty())
    })
}

/// Whether what is new is told: this VANTA is newer than the one that last
/// told it. `had`: VANTA ran here before (0.1.0 kept no such version); a
/// first start has no news.
fn has_news(had: bool, seen: &str, just_updated: bool) -> bool {
    just_updated || (had && (seen.is_empty() || update_check::is_newer(APP_VERSION, seen)))
}

/// At VANTA's start: whether it was updated since its user last saw what
/// was new.
pub fn was_updated(args: &[String]) -> bool {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return false;
    };
    let seen = settings().last_seen_version;
    let had = vanta_core::settings::settings_path(&dir).exists();
    let news = has_news(had, &seen, just_updated(args));
    if !news && seen != APP_VERSION {
        news_seen();
    }
    news
}

/// This version's news were seen.
pub fn news_seen() {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    if s.last_seen_version == APP_VERSION {
        return;
    }
    s.last_seen_version = APP_VERSION.to_owned();
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        crate::log::error("updates", &e);
    }
}

/// Opens `version`'s page on GitHub.
pub fn open_page(version: &str) {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    if version.is_empty() || !version.chars().all(plain) {
        return;
    }
    let url = format!("https://github.com/abogzah559-wq/VANTA/releases/tag/v{version}");
    if let Some(f) = fakes() {
        (f.page)(&url);
        return;
    }
    crate::report::open(&url);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_comes_a_day_after_the_last_and_not_at_the_sign_in() {
        let now = 1_000_000_000;
        assert_eq!(due(None, now), now + AFTER_START);
        assert_eq!(due(Some(now), now), now + EVERY);
        assert_eq!(due(Some(now - 3600), now), now - 3600 + EVERY);
        assert_eq!(due(Some(now - 9 * EVERY), now), now + AFTER_START);
        // The clock was set back.
        assert_eq!(due(Some(now + 9 * EVERY), now), now + EVERY);
    }

    #[test]
    fn a_failure_is_told_by_what_it_means() {
        for refused in [
            "Update refused: it is not signed by VANTA",
            "The update manifest points outside the VANTA releases",
            "No installer checksum in manifest",
        ] {
            assert_eq!(failure(refused, false), Failure::Refused);
            assert_eq!(failure(refused, true), Failure::Refused);
        }
        assert_eq!(failure("HTTP error: io", false), Failure::Look);
        assert_eq!(failure("Download HTTP error: io", true), Failure::Download);
    }

    #[test]
    fn the_news_are_told_after_an_update_and_not_at_a_first_start() {
        assert!(!has_news(false, "", false), "a first start");
        assert!(has_news(true, "", false), "0.1.0 ran here");
        assert!(has_news(true, "0.0.9", false));
        assert!(!has_news(true, APP_VERSION, false));
        assert!(!has_news(true, "99.0.0", false), "an older one put back");
        assert!(has_news(false, "", true), "the installer says so");

        let args = |all: &[&str]| all.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        assert!(just_updated(&args(&["--just-updated=0.2.0"])));
        assert!(!just_updated(&args(&["--just-updated="])));
        assert!(!just_updated(&args(&["--background"])));
    }

    /// An alert's title and its line each have one line of its width.
    #[test]
    fn the_toast_is_never_cut() {
        for language in ["en", "ar"] {
            crate::i18n::set_language(language);
            assert_eq!(super::super::toasts::cut(&message("10.20.30")), None);
        }
        crate::i18n::set_language("en");
    }
}
