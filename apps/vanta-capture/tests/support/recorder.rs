//! `vanta-capture` itself, started by a test on what it asks for, in a
//! folder of its own that goes with it.

use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use vanta_capture::protocol::{self, Event, Options, Running};

/// The recorder, on what the test asks for.
pub struct Recorder {
    pub child: Child,
    to: ChildStdin,
    from: mpsc::Receiver<Event>,
    /// What came while something else was waited for.
    before: RefCell<Vec<Event>>,
    pub folder: PathBuf,
    /// How it runs.
    #[allow(dead_code)]
    pub runs: Option<Running>,
}

/// The recorder these tests are for: the one beside this test, where both
/// were taken to another PC; the one that was just built otherwise.
pub fn program() -> PathBuf {
    let here = std::env::current_exe().unwrap_or_default();
    let beside = here.with_file_name("vanta-capture.exe");
    if beside.is_file() {
        return beside;
    }
    env!("CARGO_BIN_EXE_vanta-capture").into()
}

static NUMBER: AtomicU32 = AtomicU32::new(0);

impl Recorder {
    pub fn new(change: impl FnOnce(&mut Options)) -> Self {
        let n = NUMBER.fetch_add(1, Ordering::Relaxed);
        let name = format!("vanta-recorder-test-{}-{n}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&folder).unwrap();
        let mut options = Options {
            folder: folder.clone(),
            mic: false,
            seconds: 15,
            ..Options::default()
        };
        change(&mut options);
        let mut child = Command::new(program())
            .args(options.args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        let (tx, from) = mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                eprintln!(
                    "  recorder: {}",
                    line.split('\\').next().unwrap_or_default()
                );
                if let Some(event) = Event::parse(&line) {
                    let _ = tx.send(event);
                }
            }
        });
        let to = child.stdin.take().unwrap();
        let mut me = Self {
            child,
            to,
            from,
            before: RefCell::default(),
            folder,
            runs: None,
        };
        me.runs = me.wait(|e| match e {
            Event::Ready(runs) => Some(Some(*runs)),
            _ => None,
        });
        me
    }

    /// Whether it said something that is `right`, until now.
    #[allow(dead_code)]
    pub fn said(&self, right: impl Fn(&Event) -> bool) -> bool {
        let mut before = self.before.borrow_mut();
        before.extend(self.from.try_iter());
        before.iter().any(right)
    }

    pub fn say(&mut self, command: &protocol::Command) {
        writeln!(self.to, "{}", command.line()).unwrap();
        self.to.flush().unwrap();
    }

    /// The first event `right` takes, ten seconds at most. The others are
    /// kept for the next time.
    pub fn wait<T>(&self, right: impl Fn(&Event) -> Option<T>) -> T {
        let mut before = self.before.borrow_mut();
        if let Some(i) = before.iter().position(|e| right(e).is_some()) {
            return right(&before.remove(i)).unwrap();
        }
        let end = Instant::now() + Duration::from_secs(10);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let event = self
                .from
                .recv_timeout(left)
                .expect("the recorder says nothing");
            if let Event::Error(e) = &event {
                panic!("{e}");
            }
            if let Some(t) = right(&event) {
                return t;
            }
            before.push(event);
        }
    }
}

/// What a recorder says that is started for one screenshot; its files are in
/// `folder`.
#[allow(dead_code)]
pub fn one_shot(folder: &std::path::Path, change: impl FnOnce(&mut Options)) -> Vec<Event> {
    let mut options = Options {
        folder: folder.to_path_buf(),
        ..Options::default()
    };
    change(&mut options);
    let out = Command::new(program())
        .args(options.args())
        .arg(protocol::SHOT)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    said.lines().filter_map(Event::parse).collect()
}

impl Drop for Recorder {
    fn drop(&mut self) {
        let _ = writeln!(self.to, "quit");
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
