//! The pictures of what was captured (`05` C8): a cover for each tile, as
//! File Explorer shows it, with a video's length; and small frames from
//! all along a video, for what is under the pointer on its tile and over
//! the player's position.
//!
//! One thread makes them, one after another, and ends when there is
//! nothing more to make. The frames are made while somebody shows them
//! ([`Watch`]); those of the last few videos are kept.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use vanta_capture::movie::Movie;
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::{Poster, Ui};

use crate::lock_ext::LockSafe;
use crate::video_frames;

/// So many frames of each video, this wide at most, pixels.
pub const FRAMES: usize = 24;
const WIDTH: u32 = 256;
/// A cover's longer side, pixels, and how many are kept.
const COVER: i32 = 512;
const COVERS: usize = 200;
/// The frames of so many videos are kept: 4 MB each.
const STRIPS: usize = 4;

/// What a tile shows of a file.
#[derive(Debug, Clone, Default)]
pub struct Cover {
    pub picture: Option<Rc<Pixels>>,
    /// How long it is; not of a picture, or of a video that cannot be read.
    pub seconds: Option<u64>,
}

/// The frames of a video that are made so far.
type Strip = Rc<RefCell<Vec<Rc<Pixels>>>>;

type Hears = Box<dyn FnOnce(&Cover)>;

/// Who is told of each frame of which video: its number, and what to call.
type Watching = (u64, PathBuf, Rc<dyn Fn()>);

/// What the thread is to make.
enum Job {
    Cover(PathBuf),
    Strip(PathBuf),
}

impl Job {
    fn file(&self) -> &Path {
        match self {
            Self::Cover(file) | Self::Strip(file) => file,
        }
    }
}

/// So long at most is it waited for the thread to let go of a file.
const LEAVES: Duration = Duration::from_secs(3);

#[derive(Default)]
struct Work {
    jobs: VecDeque<Job>,
    /// The thread runs.
    runs: bool,
    /// Who shows which video's frames.
    watched: Vec<(u64, PathBuf)>,
    /// What the thread reads now.
    reads: Option<PathBuf>,
    /// What is about to be deleted: it is not read.
    leaving: Vec<PathBuf>,
}

static WORK: Mutex<Work> = Mutex::new(Work {
    jobs: VecDeque::new(),
    runs: false,
    watched: Vec::new(),
    reads: None,
    leaving: Vec::new(),
});

/// Tests: the picture of a file, and its frame `.1` of a video.
pub type Fake = Rc<dyn Fn(&Path, Option<usize>) -> Pixels>;

thread_local! {
    static COVERED: RefCell<HashMap<PathBuf, Cover>> = RefCell::default();
    static WAITS: RefCell<HashMap<PathBuf, Vec<Hears>>> = RefCell::default();
    /// The last shown is the last.
    static MADE: RefCell<Vec<(PathBuf, Strip)>> = RefCell::default();
    static HEARS: RefCell<Vec<Watching>> = RefCell::default();
    static NEXT: Cell<u64> = const { Cell::new(1) };
    static FAKE: RefCell<Option<Fake>> = const { RefCell::new(None) };
}

/// Tests: pictures from `fake`, at once, and nothing read from a drive.
pub fn use_fake(fake: Option<Fake>) {
    forget();
    FAKE.with(|f| *f.borrow_mut() = fake);
}

/// Lets go of every picture: nothing shows them any longer.
pub fn forget() {
    COVERED.with(|c| c.borrow_mut().clear());
    WAITS.with(|w| w.borrow_mut().clear());
    MADE.with(|m| m.borrow_mut().clear());
    WORK.lock_safe().jobs.clear();
}

/// The gallery or the capture panel closed: with neither open nothing
/// shows them.
pub(super) fn forget_unshown() {
    if !super::capture_gallery::is_open() && !super::capture_panel::is_open() {
        forget();
    }
}

/// Files that are deleted, or moved, until this is dropped.
pub(super) struct Leaving(Vec<PathBuf>);

/// Has the thread let go of `files`, which Windows would not delete while
/// it reads them, and waits until it did. On another thread than it.
pub(super) fn leave(files: &[PathBuf]) -> Leaving {
    WORK.lock_safe().leaving.extend_from_slice(files);
    let begun = Instant::now();
    loop {
        let reads = WORK.lock_safe().reads.clone();
        if reads.is_none_or(|f| !files.contains(&f)) || begun.elapsed() > LEAVES {
            return Leaving(files.to_vec());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Drop for Leaving {
    fn drop(&mut self) {
        let mut work = WORK.lock_safe();
        for file in &self.0 {
            if let Some(i) = work.leaving.iter().position(|f| f == file) {
                work.leaving.swap_remove(i);
            }
        }
    }
}

fn is_leaving(file: &Path) -> bool {
    WORK.lock_safe().leaving.iter().any(|f| f == file)
}

fn fake() -> Option<Fake> {
    FAKE.with(|f| f.borrow().clone())
}

/// Has `done` told what the tile of `file` shows, at once when it is known.
pub fn cover(ui: &Ui, file: &Path, done: impl FnOnce(&Cover) + 'static) {
    if let Some(fake) = fake() {
        let is_video = !vanta_capture::shot::is_picture(file);
        return done(&Cover {
            picture: Some(Rc::new(fake(file, None))),
            seconds: is_video.then_some(45),
        });
    }
    if let Some(cover) = COVERED.with(|c| c.borrow().get(file).cloned()) {
        return done(&cover);
    }
    let first = WAITS.with(|w| {
        let mut waits = w.borrow_mut();
        let waiting = waits.entry(file.to_path_buf()).or_default();
        waiting.push(Box::new(done));
        waiting.len() == 1
    });
    if first {
        make(ui, Job::Cover(file.to_path_buf()));
    }
}

/// Somebody shows the frames of a video, until this is dropped.
pub struct Watch {
    number: u64,
    file: PathBuf,
    strip: Strip,
}

impl Watch {
    /// The frame for the moment `share` of the way through the video, from
    /// those that are made; none yet, or of a video that cannot be read.
    pub fn at(&self, share: f32) -> Option<Rc<Pixels>> {
        let i = (share.clamp(0.0, 1.0) * FRAMES as f32) as usize;
        self.strip.borrow().get(i.min(FRAMES - 1)).cloned()
    }

    /// Those that are made, in order.
    pub fn frames(&self) -> Vec<Rc<Pixels>> {
        self.strip.borrow().clone()
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        HEARS.with(|h| h.borrow_mut().retain(|(n, ..)| *n != self.number));
        WORK.lock_safe().watched.retain(|(n, _)| *n != self.number);
        // Half made, it is begun again the next time.
        if self.strip.borrow().len() < FRAMES && !is_watched(&self.file) {
            MADE.with(|m| m.borrow_mut().retain(|(f, _)| *f != self.file));
        }
    }
}

fn is_watched(file: &Path) -> bool {
    let work = WORK.lock_safe();
    work.watched.iter().any(|(_, f)| f == file)
}

/// Shows the frames of the video `file`: `each` is called after every one
/// that is made.
pub fn watch(ui: &Ui, file: &Path, each: impl Fn() + 'static) -> Watch {
    let number = NEXT.with(|n| n.replace(n.get() + 1));
    let known = MADE.with(|m| {
        let mut made = m.borrow_mut();
        let at = made.iter().position(|(f, _)| f == file);
        // Shown last, it is the last to go.
        let known = at.map(|i| made.remove(i));
        let is_new = known.is_none();
        let (_, strip) = known.unwrap_or_default();
        made.push((file.to_path_buf(), Rc::clone(&strip)));
        while made.len() > STRIPS {
            made.remove(0);
        }
        (strip, is_new)
    });
    let (strip, is_new) = known;
    let watch = Watch {
        number,
        file: file.to_path_buf(),
        strip,
    };
    if let Some(fake) = fake() {
        let made = watch.strip.borrow().len();
        let rest = (made..FRAMES).map(|i| Rc::new(fake(file, Some(i))));
        watch.strip.borrow_mut().extend(rest);
        each();
        return watch;
    }
    HEARS.with(|h| {
        let each: Rc<dyn Fn()> = Rc::new(each);
        h.borrow_mut().push((number, file.to_path_buf(), each));
    });
    let watched = (number, file.to_path_buf());
    WORK.lock_safe().watched.push(watched);
    if is_new {
        make(ui, Job::Strip(file.to_path_buf()));
    }
    watch
}

fn make(ui: &Ui, job: Job) {
    let Ok(poster) = ui.poster() else {
        return;
    };
    let mut work = WORK.lock_safe();
    match job {
        // The pointer is on it now.
        Job::Strip(_) => work.jobs.push_front(job),
        Job::Cover(_) => work.jobs.push_back(job),
    }
    if work.runs {
        return;
    }
    let named = std::thread::Builder::new().name("capture-pictures".into());
    match named.spawn(move || run(&poster)) {
        Ok(_) => work.runs = true,
        Err(e) => crate::log::error("capture", &e),
    }
}

/// Makes what is asked for until nothing is.
fn run(poster: &Poster) {
    loop {
        let job = {
            let mut work = WORK.lock_safe();
            let job = work.jobs.pop_front();
            work.runs = job.is_some();
            let file = job.as_ref().map(Job::file);
            let read = file.filter(|f| !work.leaving.iter().any(|l| l == f));
            work.reads = read.map(Path::to_path_buf);
            job
        };
        match job {
            None => return,
            // Put back, its tile asks for it again.
            Some(Job::Cover(file)) if is_leaving(&file) => {
                poster.post_quiet(move || {
                    WAITS.with(|w| w.borrow_mut().remove(&file));
                });
            }
            Some(Job::Cover(file)) => {
                let (picture, seconds) = (picture(&file), seconds(&file));
                poster.post_quiet(move || {
                    let picture = picture.map(Rc::new);
                    covered(file, Cover { picture, seconds });
                });
            }
            Some(Job::Strip(file)) if !is_watched(&file) || is_leaving(&file) => {}
            Some(Job::Strip(file)) => {
                let mut i = 0;
                let made = video_frames::along(&file, FRAMES as u32, |f| {
                    let small = pixels(f.small(WIDTH));
                    let of = file.clone();
                    poster.post_quiet(move || framed(&of, i, small));
                    i += 1;
                    is_watched(&file) && !is_leaving(&file)
                });
                if let Err(e) = made {
                    crate::log::error("a video's frames", &e);
                }
            }
        }
    }
}

fn pixels((bgra, width, height): (Vec<u8>, u32, u32)) -> Pixels {
    Pixels {
        width,
        height,
        bgra,
    }
}

/// The file's picture as File Explorer has it; of a video that Windows
/// makes none of, its first one.
fn picture(file: &Path) -> Option<Pixels> {
    if let Some((mut rgba, w, h)) = crate::thumbnail::of(file, COVER) {
        for p in rgba.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        return Some(pixels((rgba, w, h)));
    }
    let mut first = None;
    let read = video_frames::along(file, 1, |f| {
        first = Some(pixels(f.small(COVER as u32)));
        false
    });
    read.ok().and(first)
}

/// How long a video is.
pub fn seconds(file: &Path) -> Option<u64> {
    if vanta_capture::shot::is_picture(file) {
        return None;
    }
    let movie = Movie::open(std::fs::File::open(file).ok()?).ok()?;
    Some((movie.long().max(0) as u64 + 5_000_000) / 10_000_000)
}

fn covered(file: PathBuf, cover: Cover) {
    let waits = WAITS.with(|w| w.borrow_mut().remove(&file));
    COVERED.with(|c| {
        let mut covers = c.borrow_mut();
        if covers.len() >= COVERS {
            covers.clear();
        }
        covers.insert(file, cover.clone());
    });
    for done in waits.into_iter().flatten() {
        done(&cover);
    }
}

/// Frame `i` of a video. Its pointer may have left and come back
/// meanwhile: then they are made from the first on again.
fn framed(file: &Path, i: usize, frame: Pixels) {
    let strip = MADE.with(|m| {
        let made = m.borrow();
        let found = made.iter().find(|(f, _)| f == file);
        found.map(|(_, strip)| Rc::clone(strip))
    });
    let Some(strip) = strip else {
        return;
    };
    if strip.borrow().len() != i {
        return;
    }
    strip.borrow_mut().push(Rc::new(frame));
    let hears: Vec<Rc<dyn Fn()>> = HEARS.with(|h| {
        let of_it = |(_, f, each): &(u64, PathBuf, Rc<dyn Fn()>)| (f == file).then(|| each.clone());
        h.borrow().iter().filter_map(of_it).collect()
    });
    for each in hears {
        each();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video whose frames VANTA itself was making could not be deleted:
    /// "Another program may have it open."
    #[test]
    fn a_file_is_let_go_of_before_it_is_deleted() {
        let file = PathBuf::from(r"D:\Clips\read now.mp4");
        WORK.lock_safe().reads = Some(file.clone());
        let theirs = file.clone();
        let thread = std::thread::spawn(move || {
            while !is_leaving(&theirs) {
                std::thread::yield_now();
            }
            std::thread::sleep(Duration::from_millis(30));
            WORK.lock_safe().reads = None;
        });
        let leaving = leave(std::slice::from_ref(&file));
        assert!(WORK.lock_safe().reads.is_none(), "waited for");
        assert!(is_leaving(&file));
        drop(leaving);
        assert!(!is_leaving(&file));
        thread.join().unwrap();
    }
}
