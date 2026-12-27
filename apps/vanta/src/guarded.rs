//! VANTA's side of its guard (`01` §4, §10). What takes state Windows
//! must get back if VANTA dies (S1's taskbar, M's microphone, a cursor
//! clip) calls [`Guard::hold`] before taking it and [`Guard::release`]
//! after giving it back. While anything is held, `vanta-guard.exe`
//! watches this process: it gives everything back if VANTA dies and starts
//! it again once, and the panic-restore hotkey (Ctrl+Alt+Shift+V) reaches
//! VANTA through it ([`Guard::on_panic`]).

use crate::i18n::tr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;
use vanta_core::guard::{self, Held, Link, Said, Watch};

/// How long [`Guard::hold`] waits for a new guard to watch.
const READY_WAIT: Duration = Duration::from_secs(5);

/// The toast the guard shows when it leaves VANTA off (`01` §10).
const LEFT_OFF_TITLE: &str = "VANTA was left off";
const LEFT_OFF_TEXT: &str = "It stopped twice within a minute. The Windows taskbar is back.";

/// How many guards ended by somebody else are followed by another.
const MOST_ENDED: u8 = 5;

type OnPanic = Arc<dyn Fn() + Send + Sync>;

/// The next link's number: one series for the process, so no two links
/// share their events' names.
static NEXT_LINK: AtomicU32 = AtomicU32::new(0);

/// This process's guard: the one [`get`] gives, or one for a test.
#[derive(Clone)]
pub struct Guard(Arc<Inner>);

struct Inner {
    /// `vanta-guard.exe`.
    program: PathBuf,
    /// The data folder: the record of what is held.
    dir: PathBuf,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// The guard watching now, while anything is held, and its link's
    /// number.
    link: Option<(u32, Arc<Link>)>,
    on_panic: Option<OnPanic>,
    /// Guards that were ended by somebody else and got a follower.
    ended: u8,
}

/// The guard of this process: `vanta-guard.exe` next to it, the record in
/// its data folder.
pub fn get() -> Option<&'static Guard> {
    static GUARD: OnceLock<Option<Guard>> = OnceLock::new();
    GUARD
        .get_or_init(|| {
            let exe = std::env::current_exe().ok()?;
            let dir = vanta_core::paths::data_dir()?;
            Some(Guard::new(exe.with_file_name(guard::PROGRAM), dir))
        })
        .as_ref()
}

impl Guard {
    pub fn new(program: PathBuf, dir: PathBuf) -> Guard {
        Guard(Arc::new(Inner {
            program,
            dir,
            state: Mutex::new(State::default()),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records `what` as held, with a guard watching first. Blocks up to
    /// [`READY_WAIT`] when a guard must start: call it off the UI thread.
    /// An error means nothing would give `what` back: it must not be taken.
    pub fn hold(&self, what: Held) -> Result<(), String> {
        let mut state = self.state();
        if state.link.is_none() {
            let number = NEXT_LINK.fetch_add(1, Ordering::Relaxed);
            state.link = Some((number, self.start(number)?));
        }
        guard::hold(&self.0.dir, what).map(drop).map_err(|e| {
            if guard::held(&self.0.dir, std::process::id()).is_empty() {
                if let Some((_, link)) = state.link.take() {
                    link.stop();
                }
            }
            format!("the guard's record: {e}")
        })
    }

    /// Records `what` as given back; the guard ends with the last.
    pub fn release(&self, what: &Held) -> Result<(), String> {
        let mut state = self.state();
        let rest =
            guard::release(&self.0.dir, what).map_err(|e| format!("the guard's record: {e}"))?;
        if rest.is_empty() {
            if let Some((_, link)) = state.link.take() {
                link.stop();
            }
        }
        Ok(())
    }

    /// What runs when the panic-restore hotkey was pressed: the guard
    /// has given everything back; VANTA hides every surface.
    pub fn on_panic(&self, f: impl Fn() + Send + Sync + 'static) {
        self.state().on_panic = Some(Arc::new(f));
    }

    /// The number of the link to the guard watching, if one does.
    pub fn watching(&self) -> Option<u32> {
        self.state().link.as_ref().map(|(number, _)| *number)
    }

    /// Starts a guard on link `number` and waits until it watches; a
    /// thread waits for the hotkey while the link lasts.
    fn start(&self, number: u32) -> Result<Arc<Link>, String> {
        let program = &self.0.program;
        let watch = Watch {
            pid: std::process::id(),
            link: number,
            dir: self.0.dir.clone(),
            recovered: std::env::args_os().any(|a| a == guard::RECOVERED),
            left_off: Some((tr(LEFT_OFF_TITLE).to_owned(), tr(LEFT_OFF_TEXT).to_owned())),
            start: vec![std::env::current_exe()
                .map_err(|e| e.to_string())?
                .into_os_string()],
        };
        let link = Arc::new(Link::start(program, &watch).map_err(|e| e.to_string())?);
        if !link.wait_ready(READY_WAIT) {
            link.stop();
            return Err(format!("{} did not start", program.display()));
        }
        let (waiting, me) = (Arc::clone(&link), self.clone());
        std::thread::Builder::new()
            .name("vanta-guard-panic".into())
            .spawn(move || {
                match waiting.wait() {
                    Said::Stopped => return,
                    Said::Gone => return me.follow(&waiting),
                    Said::Panic => {}
                }
                let run = {
                    let mut state = me.state();
                    if state
                        .link
                        .as_ref()
                        .is_some_and(|(_, l)| Arc::ptr_eq(l, &waiting))
                    {
                        state.link = None;
                    }
                    state.on_panic.clone()
                };
                if let Some(run) = run {
                    run();
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(link)
    }

    /// The guard of the link `gone` was ended (a cleaner, an antivirus)
    /// while something is held: another one watches.
    fn follow(&self, gone: &Arc<Link>) {
        let mut state = self.state();
        if !matches!(&state.link, Some((_, link)) if Arc::ptr_eq(link, gone)) {
            return;
        }
        state.link = None;
        if guard::held(&self.0.dir, std::process::id()).is_empty() {
            return;
        }
        if state.ended >= MOST_ENDED {
            crate::log::error("guard", &"it is ended again and again: none watches now");
            return;
        }
        state.ended += 1;
        let number = NEXT_LINK.fetch_add(1, Ordering::Relaxed);
        match self.start(number) {
            Ok(link) => {
                state.link = Some((number, link));
                crate::log::info("guard: it was ended; another one watches");
            }
            Err(e) => crate::log::error("guard", &e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use vanta_core::guard::win::Event;

    /// `vanta-guard.exe` as the workspace builds it, beside the tests.
    fn program() -> PathBuf {
        let exe = std::env::current_exe().unwrap();
        let program = exe.parent().unwrap().parent().unwrap().join(guard::PROGRAM);
        assert!(
            program.exists(),
            "build vanta-guard first: {}",
            program.display()
        );
        program
    }

    /// One test's guards at a time: one of them ends the guards it sees
    /// begin.
    fn alone() -> MutexGuard<'static, ()> {
        static ONE: Mutex<()> = Mutex::new(());
        ONE.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A folder of the test's own, emptied.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("vanta-guarded-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn clip(n: i32) -> Held {
        Held::CursorClip {
            left: n,
            top: n,
            right: n + 1,
            bottom: n + 1,
        }
    }

    #[test]
    fn a_guard_watches_while_anything_is_held_and_passes_the_hotkey_on() {
        let _alone = alone();
        let dir = scratch("hold");
        let g = Guard::new(program(), dir.clone());
        let pid = std::process::id();
        assert_eq!(g.watching(), None);
        g.hold(clip(1)).unwrap();
        let first = g.watching().unwrap();
        g.hold(clip(2)).unwrap();
        g.release(&clip(1)).unwrap();
        assert_eq!(g.watching(), Some(first));
        g.release(&clip(2)).unwrap();
        assert_eq!(g.watching(), None);
        assert!(guard::held(&dir, pid).is_empty());

        // A new link; the guard sets its PANIC after the hotkey.
        let (told, heard) = mpsc::channel();
        g.on_panic(move || told.send(()).unwrap());
        g.hold(clip(1)).unwrap();
        let second = g.watching().unwrap();
        assert_ne!(second, first);
        let panic = Event::open(&guard::event(pid, second, guard::PANIC)).unwrap();
        panic.set();
        heard.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(g.watching(), None);
        // What the guard would have given back with its record.
        g.release(&clip(1)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[allow(unsafe_code)] // Win32 calls, with their reason beside them.
    fn end(pid: u32) {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
        // SAFETY: a guard this test started, its handle closed once.
        unsafe {
            let process = OpenProcess(PROCESS_TERMINATE, false, pid).unwrap();
            TerminateProcess(process, 1).unwrap();
            let _ = CloseHandle(process);
        }
    }

    /// The guard's processes, each with the one that started it.
    fn guards() -> Vec<(u32, u32)> {
        let all = vanta_core::process_list::ProcessReader::default().read();
        all.unwrap()
            .iter()
            .filter(|p| p.name.eq_ignore_ascii_case(guard::PROGRAM))
            .map(|p| (p.pid, p.parent))
            .collect()
    }

    /// Ended with VANTA's tree, nothing would give the taskbar back; ended
    /// alone, another one watches.
    #[test]
    fn a_guard_is_nobody_s_child_and_is_followed_when_it_is_ended() {
        let _alone = alone();
        let dir = scratch("follow");
        let g = Guard::new(program(), dir.clone());
        let before = guards();
        g.hold(clip(1)).unwrap();
        let first = g.watching().unwrap();
        // The one that started it ends at once, but may still be there.
        let at = std::time::Instant::now();
        let mine = loop {
            let mut new = guards();
            new.retain(|p| !before.contains(p));
            let mine: Vec<u32> = new
                .iter()
                .filter(|(_, by)| *by != std::process::id())
                .filter(|(_, by)| !new.iter().any(|(pid, _)| pid == by))
                .map(|(pid, _)| *pid)
                .collect();
            if !mine.is_empty() {
                break mine;
            }
            assert!(at.elapsed() < Duration::from_secs(10), "{new:?}");
            std::thread::sleep(Duration::from_millis(20));
        };
        for pid in mine {
            end(pid);
        }
        let at = std::time::Instant::now();
        while g.watching().is_none_or(|n| n == first) {
            assert!(at.elapsed() < Duration::from_secs(10), "none followed");
            std::thread::sleep(Duration::from_millis(20));
        }
        g.release(&clip(1)).unwrap();
        assert_eq!(g.watching(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_guard_nothing_is_held() {
        let dir = scratch("none");
        let g = Guard::new(dir.join("missing.exe"), dir.clone());
        assert!(g.hold(clip(1)).is_err());
        assert_eq!(g.watching(), None);
        assert!(guard::held(&dir, std::process::id()).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
