//! A video file as it is written (`05` C4): MP4 or MKV, on a thread of its
//! own, so that a slow drive never holds up the capture. It ends in good
//! time when its drive is nearly full, and one that nobody could end (a
//! crash, no power) is finished at the next start. A recording may be held
//! and go on ([`Gate`]), have its moments marked, and go on in another file
//! when one is as long as it may be (`05` C6).

use crate::gate::Gate;
use crate::mkv::{self, MkvWriter};
use crate::mp4::{self, AudioParams, Mp4Writer, VideoParams};
use crate::ring::{Kind, Snapshot};
use crate::shelf::put;
use crate::stream::Cut;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// What is left free on a drive, whatever is recorded.
pub const LEAST_FREE: u64 = 2 << 30;

/// The most that waits for a drive that is slower than the video.
const MOST_WAITING: u64 = 256 << 20;

/// The kind of file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Form {
    #[default]
    Mp4,
    Mkv,
}

impl Form {
    /// Its word in the settings and on the command line, and what its files
    /// end in.
    pub fn word(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
        }
    }

    pub fn parse(word: &str) -> Self {
        if word == "mkv" {
            Self::Mkv
        } else {
            Self::Mp4
        }
    }
}

/// What takes a video's packets.
pub trait Takes {
    fn video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()>;
    fn sound(&mut self, track: usize, time: i64, data: &[u8]) -> io::Result<()>;
    /// A chapter begins here; heard after the first picture only.
    fn mark(&mut self, _time: i64) {}
}

impl<W: Write + Seek> Takes for Mp4Writer<W> {
    fn mark(&mut self, time: i64) {
        Self::mark(self, time);
    }

    fn video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        self.write_video(time, key, data)
    }

    fn sound(&mut self, track: usize, time: i64, data: &[u8]) -> io::Result<()> {
        self.write_audio(track, time, data)
    }
}

impl<W: Write + Seek> Takes for MkvWriter<W> {
    fn mark(&mut self, time: i64) {
        Self::mark(self, time);
    }

    fn video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        self.write_video(time, key, data)
    }

    fn sound(&mut self, track: usize, time: i64, data: &[u8]) -> io::Result<()> {
        self.write_audio(track, time, data)
    }
}

/// The most that a file may have and still be thrown away because nothing
/// in it can be shown: more than its first piece ever is.
const FIRST_PIECE: u64 = 64 << 20;

/// The file, and whether to wait until the drive has all of it when told
/// that a piece is whole.
struct Disk(File, bool);

impl Read for Disk {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.0.read(data)
    }
}

impl Cut for Disk {
    fn cut(&mut self, long: u64) -> io::Result<()> {
        self.0.set_len(long)
    }
}

impl Write for Disk {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.1 {
            self.0.sync_data()?;
        }
        Ok(())
    }
}

impl Seek for Disk {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.0.seek(to)
    }
}

enum Writer {
    Mp4(Box<Mp4Writer<Disk>>),
    Mkv(Box<MkvWriter<Disk>>),
}

impl Writer {
    fn new(file: File, plan: &Plan) -> io::Result<Self> {
        let (file, video) = (Disk(file, plan.live), plan.video.clone());
        Ok(match plan.form {
            Form::Mp4 => Self::Mp4(Box::new(Mp4Writer::new(file, video, &plan.audio)?)),
            Form::Mkv => Self::Mkv(Box::new(MkvWriter::new(file, video, &plan.audio)?)),
        })
    }

    fn takes(&mut self) -> &mut dyn Takes {
        match self {
            Self::Mp4(w) => w.as_mut(),
            Self::Mkv(w) => w.as_mut(),
        }
    }

    /// How long the video in it is, 100 ns.
    fn long(&self) -> i64 {
        match self {
            Self::Mp4(w) => w.video_duration(),
            Self::Mkv(w) => w.video_duration(),
        }
    }

    fn mark(&mut self, time: i64) {
        self.takes().mark(time);
    }

    /// Makes it whole, on the drive: the last steps wait for each other,
    /// whatever it is.
    fn finish(mut self) -> io::Result<()> {
        match &mut self {
            Self::Mp4(w) => w.out.1 = true,
            Self::Mkv(w) => w.out.1 = true,
        }
        match self {
            Self::Mp4(w) => w.finish().map(drop),
            Self::Mkv(w) => w.finish().map(drop),
        }
    }
}

/// Makes a whole file of what `fill` has it take, about `long` bytes, at
/// once; nothing is left of one that could not be made.
pub fn make(
    path: &Path,
    (form, video, audio): (Form, &VideoParams, &[AudioParams]),
    long: u64,
    fill: impl FnOnce(&mut dyn Takes) -> io::Result<()>,
) -> io::Result<()> {
    if free(path).is_some_and(|free| free < LEAST_FREE + long) {
        return Err(full());
    }
    let plan = Plan {
        path: path.to_path_buf(),
        form,
        video: video.clone(),
        audio: audio.to_vec(),
        long,
        live: false,
        open: None,
        split: None,
    };
    let file = alone().create_new(true).open(path)?;
    let done = Writer::new(file, &plan).and_then(|mut writer| {
        fill(writer.takes())?;
        writer.finish()
    });
    if done.is_err() {
        let _ = std::fs::remove_file(path);
    }
    done
}

/// Why a file ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Asked,
    /// Its drive is nearly full.
    Full,
    /// Its drive does not keep up.
    Slow,
}

/// How it ended. With an error, what had come to the drive is a whole file
/// all the same, or is made one at the next start.
#[derive(Debug)]
pub struct End {
    pub path: PathBuf,
    pub why: Why,
    pub result: io::Result<()>,
    /// The recording goes on in another file.
    pub goes_on: bool,
}

/// When a recording goes on in another file, and in which.
pub struct Split {
    /// At the first key frame after about so long, 100 ns.
    pub long: i64,
    pub next: Box<dyn Fn() -> PathBuf + Send>,
}

/// What a file is to be.
pub struct Plan {
    pub path: PathBuf,
    pub form: Form,
    pub video: VideoParams,
    pub audio: Vec<AudioParams>,
    /// How much there is of it already, bytes.
    pub long: u64,
    /// It goes on being recorded: every piece is on the drive before the
    /// next, whatever happens to the PC.
    pub live: bool,
    /// Where the files that are not finished are noted.
    pub open: Option<PathBuf>,
    pub split: Option<Split>,
}

enum Piece {
    Packet(Kind, i64, Vec<u8>),
    Clip(Snapshot),
    /// Held since this moment, or no longer.
    Hold(bool, i64),
    Mark(i64),
    End(Why),
}

/// Sound comes after its picture, but never by so much, 100 ns.
const SETTLED: i64 = 20_000_000;

/// As good as the whole length, 100 ns.
const NEARLY: i64 = 1_000_000;

/// The files of a recording, one after the other.
struct Reel<'a> {
    plan: Plan,
    ended: &'a mut dyn FnMut(End),
    writer: Writer,
    /// The file before this one, until the last of its sound came: up to
    /// when it goes.
    before: Option<(PathBuf, Writer, i64)>,
}

impl Reel<'_> {
    /// Makes `writer`'s file whole and tells of it.
    fn close(&mut self, path: PathBuf, writer: Writer, end: (Why, io::Result<()>, bool)) {
        let (why, result, goes_on) = end;
        let result = result.and_then(|()| writer.finish());
        // After an error the writer does not know what came to the drive;
        // the file does.
        if result.is_ok() || finish(&path).is_ok() {
            note(self.plan.open.as_deref(), &path, false);
        }
        (self.ended)(End {
            path,
            why,
            result,
            goes_on,
        });
    }

    fn close_before(&mut self) {
        if let Some((path, writer, _)) = self.before.take() {
            self.close(path, writer, (Why::Asked, Ok(()), true));
        }
    }

    /// Goes on in another file from the picture at `time` on. Where that
    /// cannot be made it goes on in this one.
    fn turn(&mut self, time: i64) {
        let Some(split) = &self.plan.split else {
            return;
        };
        let path = (split.next)();
        let file = std::fs::create_dir_all(path.parent().unwrap_or(&path))
            .and_then(|()| alone().create_new(true).open(&path));
        let writer = file.and_then(|f| {
            // One that nothing could be written in does not stay behind.
            Writer::new(f, &self.plan).inspect_err(|_| {
                let _ = std::fs::remove_file(&path);
            })
        });
        let Ok(writer) = writer else {
            self.plan.split = None;
            return;
        };
        note(self.plan.open.as_deref(), &path, true);
        self.close_before();
        let path = std::mem::replace(&mut self.plan.path, path);
        let writer = std::mem::replace(&mut self.writer, writer);
        self.before = Some((path, writer, time));
    }

    fn mark(&mut self, time: i64) {
        match &mut self.before {
            Some((_, writer, to)) if time < *to => writer.mark(time),
            _ => self.writer.mark(time),
        }
    }

    fn end(mut self, why: Why, result: io::Result<()>) {
        self.close_before();
        let Self {
            plan,
            ended,
            writer,
            before: _,
        } = self;
        let result = result.and_then(|()| writer.finish());
        if result.is_ok() || finish(&plan.path).is_ok() {
            note(plan.open.as_deref(), &plan.path, false);
        }
        ended(End {
            path: plan.path,
            why,
            result,
            goes_on: false,
        });
    }
}

impl Takes for Reel<'_> {
    fn video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        // A file's own count is a little off the clock.
        let most = self.plan.split.as_ref().map(|s| s.long - NEARLY);
        if key && most.is_some_and(|most| self.writer.long() >= most) {
            self.turn(time);
        }
        let last = self.before.as_ref().map(|(.., to)| to + SETTLED);
        if last.is_some_and(|last| time >= last) {
            self.close_before();
        }
        self.writer.takes().video(time, key, data)
    }

    fn sound(&mut self, track: usize, time: i64, data: &[u8]) -> io::Result<()> {
        match &mut self.before {
            Some((_, writer, to)) if time < *to => writer.takes().sound(track, time, data),
            _ => self.writer.takes().sound(track, time, data),
        }
    }
}

/// What is in a recording, on its way to its files.
struct Gated<'g, 'a> {
    gate: &'g mut Gate,
    reel: &'g mut Reel<'a>,
}

impl Gated<'_, '_> {
    fn pass(&mut self, kind: Kind, time: i64, data: &[u8]) -> io::Result<()> {
        let mut done = Ok(());
        let reel = &mut *self.reel;
        self.gate.pass(kind, time, data, &mut |kind, time, data| {
            if done.is_ok() {
                done = match kind {
                    Kind::Video { key } => reel.video(time, key, data),
                    Kind::Sound(track) => reel.sound(track.into(), time, data),
                };
            }
        });
        done
    }
}

impl Takes for Gated<'_, '_> {
    fn video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        self.pass(Kind::Video { key }, time, data)
    }

    fn sound(&mut self, track: usize, time: i64, data: &[u8]) -> io::Result<()> {
        self.pass(Kind::Sound(track as u8), time, data)
    }
}

/// A file being written.
pub struct Film {
    to: mpsc::Sender<Piece>,
    waits: Arc<AtomicU64>,
    over: Arc<AtomicBool>,
    slow: bool,
    held: bool,
    thread: JoinHandle<()>,
}

/// How much room a file's drive has.
type Room = Box<dyn Fn(&Path) -> Option<u64> + Send>;

impl Film {
    /// Begins the file; `ended` is called for each file there is, on the
    /// film's own thread, however it ends.
    pub fn begin(plan: Plan, ended: impl FnMut(End) + Send + 'static) -> io::Result<Self> {
        Self::begin_with(plan, Box::new(free), ended)
    }

    fn begin_with(
        plan: Plan,
        room: Room,
        mut ended: impl FnMut(End) + Send + 'static,
    ) -> io::Result<Self> {
        if let Some(dir) = plan.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        if room(&plan.path).is_some_and(|free| free < LEAST_FREE + plan.long) {
            return Err(full());
        }
        let file = alone().create_new(true).open(&plan.path)?;
        note(plan.open.as_deref(), &plan.path, true);
        let writer = Writer::new(file, &plan)?;
        let (to, from) = mpsc::channel();
        let waits = Arc::new(AtomicU64::new(0));
        let left = Arc::clone(&waits);
        let over = Arc::new(AtomicBool::new(false));
        let is_over = Arc::clone(&over);
        let thread = std::thread::Builder::new()
            .name("film".into())
            .spawn(move || {
                let mut told = |end: End| {
                    if !end.goes_on {
                        is_over.store(true, Ordering::Release);
                    }
                    ended(end);
                };
                let mut reel = Reel {
                    plan,
                    ended: &mut told,
                    writer,
                    before: None,
                };
                let (why, result) = write(&mut reel, &from, &left, &room);
                reel.end(why, result);
            })?;
        Ok(Self {
            to,
            waits,
            over,
            slow: false,
            held: false,
            thread,
        })
    }

    /// What the ring has of the moment before it began.
    pub fn clip(&self, clip: Snapshot) {
        let _ = self.to.send(Piece::Clip(clip));
    }

    pub fn push(&mut self, kind: Kind, time: i64, data: &[u8]) {
        if self.slow {
            return;
        }
        let waits = self.waits.fetch_add(data.len() as u64, Ordering::Relaxed);
        if waits > MOST_WAITING {
            self.slow = true;
            let _ = self.to.send(Piece::End(Why::Slow));
            return;
        }
        let _ = self.to.send(Piece::Packet(kind, time, data.to_vec()));
    }

    /// Nothing from `at` on is in it, or it goes on at the next key frame.
    /// `false`: so it is already.
    pub fn hold(&mut self, held: bool, at: i64) -> bool {
        let new = std::mem::replace(&mut self.held, held) != held;
        if new {
            let _ = self.to.send(Piece::Hold(held, at));
        }
        new
    }

    /// Marks a moment: a chapter begins there.
    pub fn mark(&self, at: i64) {
        let _ = self.to.send(Piece::Mark(at));
    }

    /// It ended by itself: nothing more is taken.
    pub fn is_over(&self) -> bool {
        self.over.load(Ordering::Acquire)
    }

    /// Ends it and waits until it is whole.
    pub fn end(self) {
        let _ = self.to.send(Piece::End(Why::Asked));
        let _ = self.thread.join();
    }
}

fn write(
    reel: &mut Reel,
    from: &mpsc::Receiver<Piece>,
    waits: &AtomicU64,
    room: &Room,
) -> (Why, io::Result<()>) {
    let mut looked = Instant::now();
    let mut gate = Gate::default();
    loop {
        let mut to = Gated {
            gate: &mut gate,
            reel,
        };
        let done = match from.recv() {
            Ok(Piece::Packet(kind, time, data)) => {
                waits.fetch_sub(data.len() as u64, Ordering::Relaxed);
                to.pass(kind, time, &data)
            }
            Ok(Piece::Clip(clip)) => clip.write(&mut to),
            Ok(Piece::Hold(true, at)) => {
                gate.pause(at);
                Ok(())
            }
            Ok(Piece::Hold(false, at)) => {
                gate.go_on(at);
                Ok(())
            }
            Ok(Piece::Mark(at)) => {
                reel.mark(gate.moment(at));
                Ok(())
            }
            Ok(Piece::End(why)) => return (why, Ok(())),
            Err(_) => return (Why::Asked, Ok(())),
        };
        let free = || room(&reel.plan.path);
        if done.is_err() {
            let full = free().is_some_and(|free| free < LEAST_FREE);
            return (if full { Why::Full } else { Why::Asked }, done);
        }
        // At the highest rate there is, some 20 MB go in a second.
        if looked.elapsed() >= Duration::from_secs(1) {
            looked = Instant::now();
            if free().is_some_and(|free| free < LEAST_FREE) {
                return (Why::Full, Ok(()));
            }
        }
    }
}

fn full() -> io::Error {
    io::Error::new(io::ErrorKind::StorageFull, "the drive is nearly full")
}

/// A file that others may read meanwhile, and nobody else may write.
fn alone() -> OpenOptions {
    let mut how = OpenOptions::new();
    how.read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        how.share_mode(1); // FILE_SHARE_READ
    }
    how
}

/// How much is free for us on the drive of `path`, whose folder is there.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn free(path: &Path) -> Option<u64> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let dir = HSTRING::from(path.parent()?);
    let mut free = 0;
    // SAFETY: a folder's name and a number written here.
    unsafe { GetDiskFreeSpaceExW(&dir, Some(&mut free), None, None) }.ok()?;
    Some(free)
}

#[cfg(not(windows))]
pub fn free(_: &Path) -> Option<u64> {
    None
}

/// Writes down that `path` is being written, or no longer.
fn note(list: Option<&Path>, path: &Path, open: bool) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(list) = list else {
        return;
    };
    let _ours = hold(list);
    // One that cannot be read is not written over: others are on it.
    let Ok(mut all) = named(list) else {
        return;
    };
    all.retain(|p| p != path);
    if open {
        all.push(path.to_path_buf());
    }
    if all.is_empty() {
        let _ = std::fs::remove_file(list);
        return;
    }
    let lines: Vec<String> = all
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let _ = put(list, &lines.join("\n"));
}

/// Holds `list` against other recorders until it is let go: two may run
/// for a moment, and what one writes down the other must not lose. After
/// two seconds it goes on without.
fn hold(list: &Path) -> Option<File> {
    let mut how = OpenOptions::new();
    how.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Nobody else, and gone when it is closed.
        how.share_mode(0).custom_flags(0x0400_0000);
    }
    let lock = list.with_extension("held");
    let _ = std::fs::create_dir_all(list.parent()?);
    for _ in 0..200 {
        if let Ok(file) = how.open(&lock) {
            return Some(file);
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    None
}

/// The files that were being written when `list` was last changed.
pub fn noted(list: &Path) -> Vec<PathBuf> {
    named(list).unwrap_or_default()
}

fn named(list: &Path) -> io::Result<Vec<PathBuf>> {
    let text = crate::shelf::read(list)?;
    let lines = text.lines().filter(|l| !l.is_empty());
    Ok(lines.map(PathBuf::from).collect())
}

/// Finishes `files`, noted in `list`, that nobody could end, and says which
/// are whole now. One that cannot be opened (something has it, its drive is
/// not there) stays noted.
pub fn finish_open(list: &Path, files: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut done = Vec::new();
    for path in files {
        let there = path.parent().is_some_and(Path::exists);
        match finish(&path) {
            Ok(whole) => {
                note(Some(list), &path, false);
                if whole {
                    done.push(path);
                }
            }
            Err(e) if there && e.kind() == io::ErrorKind::NotFound => {
                note(Some(list), &path, false);
            }
            Err(_) => {}
        }
    }
    done
}

/// Makes the file at `path` whole. `false`: nothing had been recorded, and
/// it is gone.
fn finish(path: &Path) -> io::Result<bool> {
    let mut file = Disk(alone().open(path)?, true);
    let long = file.0.metadata()?.len();
    let mut head = Vec::new();
    Read::by_ref(&mut file).take(4).read_to_end(&mut head)?;
    let mkv = head == [0x1A, 0x45, 0xDF, 0xA3];
    let whole = if mkv {
        mkv::mend(&mut file)?
    } else {
        mp4::mend(&mut file)?
    };
    // Ended before its first two seconds were on the drive.
    let nothing = |file: &mut Disk| {
        let blank = head.iter().all(|b| *b == 0);
        io::Result::Ok(mkv || blank || mp4::is_empty(file)?)
    };
    if !whole && long < FIRST_PIECE && nothing(&mut file)? {
        drop(file);
        std::fs::remove_file(path)?;
        return Ok(false);
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn two_recorders_do_not_lose_each_others_notes() {
        let dir = Dir::new("held");
        let list = dir.list();
        let held = hold(&list).unwrap();
        let other = {
            let list = list.clone();
            std::thread::spawn(move || note(Some(&list), Path::new("b.mp4"), true))
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!other.is_finished() && noted(&list).is_empty());
        put(&list, "a.mp4").unwrap();
        drop(held);
        other.join().unwrap();
        assert_eq!(noted(&list), [Path::new("a.mp4"), Path::new("b.mp4")]);
        assert!(!list.with_extension("held").exists());
    }

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("film-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn list(&self) -> PathBuf {
            self.0.join("data").join("being recorded.txt")
        }

        fn plan(&self, form: Form) -> Plan {
            Plan {
                path: self.0.join("Game").join(format!("a b.{}", form.word())),
                form,
                video: VideoParams {
                    width: 4,
                    height: 4,
                    codec: Default::default(),
                    colour: Default::default(),
                },
                audio: vec![AudioParams {
                    name: "Mix",
                    sample_rate: 48_000,
                    channels: 2,
                }],
                long: 0,
                live: true,
                open: Some(self.list()),
                split: None,
            }
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const START: [u8; 21] = [
        0, 0, 0, 1, 0x67, 100, 0, 40, 0, 0, 0, 1, 0x68, 0xEE, 0, 0, 0, 1, 0x65, 1, 2,
    ];

    /// 30 pictures a second with a key frame every two, and sound.
    fn feed(from: i64, to: i64, mut each: impl FnMut(Kind, i64, &[u8])) {
        for i in from * 30..to * 30 {
            let (time, key) = (i * 333_333, i % 60 == 0);
            let data: &[u8] = if key {
                &START
            } else {
                &[0, 0, 0, 1, 0x41, 3, 4]
            };
            each(Kind::Video { key }, time, data);
            each(Kind::Sound(0), time, &[0x21, 0x10]);
        }
    }

    type Ended = mpsc::Receiver<End>;

    fn begin(plan: Plan, room: Room) -> io::Result<(Film, Ended)> {
        let (tx, rx) = mpsc::channel();
        let film = Film::begin_with(plan, room, move |end| {
            let _ = tx.send(end);
        })?;
        Ok((film, rx))
    }

    #[test]
    fn a_file_is_noted_until_it_is_whole() {
        let dir = Dir::new("whole");
        for form in [Form::Mp4, Form::Mkv] {
            let (mut film, ended) = begin(dir.plan(form), Box::new(|_| None)).unwrap();
            let path = dir.plan(form).path;
            assert_eq!(noted(&dir.list()), [path.as_path()]);
            feed(0, 5, |kind, time, data| film.push(kind, time, data));
            film.end();
            let end = ended.recv().unwrap();
            assert!(end.path == path && end.why == Why::Asked && end.result.is_ok());
            assert!(!dir.list().exists());
            assert!(std::fs::metadata(&path).unwrap().len() > 1000);
        }
    }

    /// How long the video in a file is, seconds: its last sample's index.
    fn seconds(path: &Path) -> f64 {
        let file = std::fs::read(path).unwrap();
        let at = file.windows(4).rposition(|w| w == b"mvhd").unwrap();
        let ms: [u8; 4] = file[at + 20..at + 24].try_into().unwrap();
        f64::from(u32::from_be_bytes(ms)) / 1000.0
    }

    #[test]
    fn what_is_held_is_not_in_the_file() {
        let dir = Dir::new("on-hold");
        let (mut film, ended) = begin(dir.plan(Form::Mp4), Box::new(|_| None)).unwrap();
        feed(0, 5, |kind, time, data| film.push(kind, time, data));
        assert!(film.hold(true, 50_000_000));
        assert!(!film.hold(true, 60_000_000));
        feed(5, 11, |kind, time, data| film.push(kind, time, data));
        film.mark(80_000_000);
        assert!(film.hold(false, 110_000_000));
        // It goes on at the key frame at 12.
        feed(11, 15, |kind, time, data| film.push(kind, time, data));
        film.end();
        let end = ended.recv().unwrap();
        assert!(end.result.is_ok() && !end.goes_on);
        let long = seconds(&end.path);
        assert!((long - 8.0).abs() < 0.1, "{long}");
        let file = std::fs::read(&end.path).unwrap();
        let at = file.windows(4).position(|w| w == b"chpl").unwrap();
        // The second chapter begins where it was held.
        assert_eq!(file[at + 12], 2);
        assert_eq!(file[at + 23..at + 31], 50_000_000i64.to_be_bytes());
    }

    #[test]
    fn a_long_recording_goes_on_in_another_file() {
        let dir = Dir::new("split");
        let next = dir.0.join("Game");
        let made = AtomicU64::new(1);
        let split = Split {
            long: 40_000_000,
            next: Box::new(move || {
                next.join(format!("{}.mp4", made.fetch_add(1, Ordering::Relaxed)))
            }),
        };
        let plan = Plan {
            split: Some(split),
            ..dir.plan(Form::Mp4)
        };
        let first = plan.path.clone();
        let (mut film, ended) = begin(plan, Box::new(|_| None)).unwrap();
        // Sound comes a tenth of a second late.
        let mut late = std::collections::VecDeque::new();
        feed(0, 11, |kind, time, data| {
            if let Kind::Sound(_) = kind {
                late.push_back((time, data.to_vec()));
                if late.len() > 3 {
                    let (time, data) = late.pop_front().unwrap();
                    film.push(kind, time, &data);
                }
            } else {
                film.push(kind, time, data);
            }
        });
        film.mark(50_000_000);
        film.end();
        let files: Vec<End> = ended.try_iter().collect();
        let of = |f: &dyn Fn(&End) -> bool| files.iter().map(f).collect::<Vec<_>>();
        assert_eq!(of(&|e| e.goes_on), [true, true, false]);
        assert_eq!(files[0].path, first);
        assert!(files.iter().all(|e| e.result.is_ok() && e.path.exists()));
        for (end, right) in files.iter().zip([4.0, 4.0, 3.0]) {
            let long = seconds(&end.path);
            assert!((long - right).abs() < 0.1, "{long}");
        }
        assert!(!dir.list().exists());
    }

    /// The drive fills up while it is recorded: the file ends, whole.
    #[test]
    fn a_recording_ends_before_its_drive_is_full() {
        let dir = Dir::new("full");
        let looks = AtomicU64::new(0);
        let room = move |_: &Path| {
            let n = looks.fetch_add(1, Ordering::Relaxed);
            Some(if n < 2 { LEAST_FREE } else { LEAST_FREE - 1 })
        };
        let (mut film, ended) = begin(dir.plan(Form::Mp4), Box::new(room)).unwrap();
        let mut at = 0;
        let end = loop {
            feed(at, at + 1, |kind, time, data| film.push(kind, time, data));
            at += 1;
            if let Ok(end) = ended.recv_timeout(Duration::from_millis(100)) {
                break end;
            }
            assert!(at < 100, "it goes on");
        };
        assert!(end.why == Why::Full && end.result.is_ok());
        let file = std::fs::read(&end.path).unwrap();
        // One index, for all of it.
        assert_eq!(&file[40..44], b"mdat");
        assert!(!dir.list().exists());
        film.end();
    }

    #[test]
    fn on_a_full_drive_nothing_begins() {
        let dir = Dir::new("refused");
        let refused = |long, free| {
            let plan = Plan {
                long,
                ..dir.plan(Form::Mp4)
            };
            let result = begin(plan, Box::new(move |_| Some(free)));
            result.err().map(|e| e.kind())
        };
        let full = Some(io::ErrorKind::StorageFull);
        assert_eq!(refused(0, LEAST_FREE - 1), full);
        assert_eq!(refused(500 << 20, LEAST_FREE + (400 << 20)), full);
        assert!(!dir.plan(Form::Mp4).path.exists() && !dir.list().exists());
        assert_eq!(refused(500 << 20, LEAST_FREE + (500 << 20)), None);
    }

    /// Writes a file as far as a crash lets it.
    fn cut_off(dir: &Dir, secs: i64) -> PathBuf {
        let plan = dir.plan(Form::Mp4);
        std::fs::create_dir_all(plan.path.parent().unwrap()).unwrap();
        let file = File::create(&plan.path).unwrap();
        note(plan.open.as_deref(), &plan.path, true);
        let mut w = Writer::new(file, &plan).unwrap();
        feed(0, secs, |kind, time, data| match kind {
            Kind::Video { key } => w.takes().video(time, key, data).unwrap(),
            Kind::Sound(n) => w.takes().sound(n.into(), time, data).unwrap(),
        });
        plan.path
    }

    #[test]
    fn what_a_crash_cut_off_is_finished_at_the_next_start() {
        let dir = Dir::new("mended");
        let path = cut_off(&dir, 9);
        assert_eq!(&std::fs::read(&path).unwrap()[40..44], b"free");
        let done = finish_open(&dir.list(), noted(&dir.list()));
        assert_eq!(done, [path.as_path()]);
        assert_eq!(&std::fs::read(&path).unwrap()[40..44], b"mdat");
        assert!(!dir.list().exists());
        // Nothing to do for one that is whole.
        let whole = std::fs::read(&path).unwrap();
        note(Some(&dir.list()), &path, true);
        assert_eq!(
            finish_open(&dir.list(), noted(&dir.list())),
            [path.as_path()]
        );
        assert_eq!(std::fs::read(&path).unwrap(), whole);
    }

    #[test]
    fn a_recording_cut_off_at_once_leaves_no_file() {
        let dir = Dir::new("empty");
        let path = cut_off(&dir, 1);
        assert!(path.exists());
        assert!(finish_open(&dir.list(), noted(&dir.list())).is_empty());
        assert!(!path.exists() && !dir.list().exists());
    }

    /// The drive's fault, not the end of the recording: what is not whole is
    /// not left behind, nor noted for ever.
    #[test]
    fn a_recording_that_fails_leaves_what_can_be_played_or_nothing() {
        let dir = Dir::new("failed");
        for form in [Form::Mp4, Form::Mkv] {
            let (mut film, ended) = begin(dir.plan(form), Box::new(|_| None)).unwrap();
            // Pictures that never say what they are cannot be written.
            for i in 0..5 {
                let picture = [0, 0, 0, 1, 0x65, 1, 2];
                film.push(Kind::Video { key: true }, i * 20_000_000, &picture);
            }
            film.end();
            let end = ended.recv().unwrap();
            assert!(end.result.is_err());
            assert!(!end.path.exists() && !dir.list().exists());
        }
    }

    /// What is done to a file.
    #[derive(Clone)]
    enum Op {
        Write(u64, Vec<u8>),
        Cut(u64),
    }

    impl Op {
        fn on(&self, file: &mut Vec<u8>) {
            match self {
                Self::Write(at, data) => {
                    let (at, to) = (*at as usize, *at as usize + data.len());
                    file.resize(file.len().max(to), 0);
                    file[at..to].copy_from_slice(data);
                }
                Self::Cut(long) => file.truncate(*long as usize),
            }
        }
    }

    /// A drive whose power may go at any moment. What was done before the
    /// last flush is there; of what came after it any part may be missing.
    #[derive(Default)]
    struct Drive {
        now: Vec<u8>,
        at: u64,
        /// The file at each flush, and what was done since the last.
        safe: Vec<Vec<u8>>,
        since: Vec<Op>,
        /// What a power cut would have left: after how many flushes, and
        /// the file.
        cuts: Vec<(usize, Vec<u8>)>,
        /// Fails at the write after so many, half of which is written.
        fails: Option<usize>,
    }

    impl Drive {
        fn of(file: Vec<u8>) -> Self {
            Self {
                now: file.clone(),
                safe: vec![file],
                ..Self::default()
            }
        }

        fn do_it(&mut self, op: Op) {
            op.on(&mut self.now);
            self.since.push(op);
            let safe = self.safe.last().cloned().unwrap_or_default();
            let mut left = |ops: &[Op]| {
                let mut file = safe.clone();
                ops.iter().for_each(|op| op.on(&mut file));
                self.cuts.push((self.safe.len(), file));
            };
            // All of it, all but one, and the last half there: a longer file
            // has its new length and zeros.
            left(&self.since);
            for i in 0..self.since.len() {
                let mut ops = self.since.clone();
                ops.remove(i);
                left(&ops);
            }
            if let Some(Op::Write(at, data)) = self.since.last() {
                if data.len() > 512 {
                    for there in [0, 40, data.len() / 2, data.len() - 40] {
                        let mut half = vec![0; data.len()];
                        half[..there].copy_from_slice(&data[..there]);
                        let mut ops = self.since.clone();
                        ops.pop();
                        ops.push(Op::Write(*at, half));
                        left(&ops);
                    }
                }
            }
        }
    }

    impl Write for Drive {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            let data = match &mut self.fails {
                Some(0) => return Err(io::ErrorKind::StorageFull.into()),
                Some(1) if data.len() > 512 => &data[..data.len() / 2],
                Some(1) => return Err(io::ErrorKind::StorageFull.into()),
                _ => data,
            };
            self.fails = self.fails.map(|n| n - 1);
            self.do_it(Op::Write(self.at, data.to_vec()));
            self.at += data.len() as u64;
            Ok(data.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.safe.push(self.now.clone());
            self.since.clear();
            Ok(())
        }
    }

    impl Read for Drive {
        fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
            let n = (&self.now[self.at.min(self.now.len() as u64) as usize..]).read(data)?;
            self.at += n as u64;
            Ok(n)
        }
    }

    impl Seek for Drive {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.at = match to {
                SeekFrom::Start(at) => at,
                SeekFrom::End(by) => self.now.len().saturating_add_signed(by as isize) as u64,
                SeekFrom::Current(by) => self.at.saturating_add_signed(by),
            };
            Ok(self.at)
        }
    }

    impl Cut for Drive {
        fn cut(&mut self, long: u64) -> io::Result<()> {
            self.do_it(Op::Cut(long));
            Ok(())
        }
    }

    /// Records nine seconds to such a drive; its error, if it has one.
    fn record(form: Form, drive: &mut Drive) -> io::Result<()> {
        struct To<'d>(&'d mut Drive);
        impl Write for To<'_> {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                self.0.write(data)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        impl Seek for To<'_> {
            fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
                self.0.seek(to)
            }
        }
        fn all(w: &mut dyn Takes) -> io::Result<()> {
            let mut result = Ok(());
            feed(0, 9, |kind, time, data| {
                if result.is_ok() {
                    result = match kind {
                        Kind::Video { key } => w.video(time, key, data),
                        Kind::Sound(n) => w.sound(n.into(), time, data),
                    };
                }
            });
            result
        }
        let dir = Dir::new("power");
        let Plan { video, audio, .. } = dir.plan(form);
        match form {
            Form::Mp4 => {
                let mut w = Mp4Writer::new(To(drive), video, &audio)?;
                all(&mut w)?;
                w.finish().map(drop)
            }
            Form::Mkv => {
                let mut w = MkvWriter::new(To(drive), video, &audio)?;
                all(&mut w)?;
                w.finish().map(drop)
            }
        }
    }

    fn mend<F: Read + Write + Seek + Cut>(form: Form, file: &mut F) -> bool {
        let done = match form {
            Form::Mp4 => mp4::mend(file),
            Form::Mkv => mkv::mend(file),
        };
        done.unwrap()
    }

    fn mended(form: Form, file: &[u8]) -> (bool, Vec<u8>) {
        let mut file = io::Cursor::new(file.to_vec());
        (mend(form, &mut file), file.into_inner())
    }

    /// Whenever the power goes, while it is recorded, while it is ended or
    /// while it is mended: all that was on the drive becomes one whole file.
    #[test]
    fn a_power_cut_at_any_moment_costs_the_last_piece_at_most() {
        for form in [Form::Mp4, Form::Mkv] {
            let mut drive = Drive::default();
            record(form, &mut drive).unwrap();
            // What each flush made certain, as a whole file.
            let whole: Vec<_> = drive.safe.iter().map(|f| mended(form, f).1).collect();
            assert_eq!(whole.len(), 7, "five pieces, the lists, the length");
            assert!(whole[4] == drive.now && whole[6] == drive.now);
            for (n, (flushes, cut)) in drive.cuts.iter().enumerate() {
                let (done, file) = mended(form, cut);
                if *flushes == 0 && !done {
                    continue;
                }
                let from = flushes.saturating_sub(1);
                assert!(whole[from..].contains(&file), "{form:?}: cut {n}");
                // Once more while that is mended.
                let mut again = Drive::of(cut.clone());
                mend(form, &mut again);
                for (m, (_, cut)) in again.cuts.iter().enumerate() {
                    let file = mended(form, cut).1;
                    assert!(whole[from..].contains(&file), "{form:?}: cut {n}, {m}");
                }
            }
        }
    }

    /// The drive refuses to write more (it was taken out, or is full): what
    /// had come to it before is a whole file.
    #[test]
    fn a_write_that_fails_costs_what_was_not_written() {
        for form in [Form::Mp4, Form::Mkv] {
            let mut good = Drive::default();
            record(form, &mut good).unwrap();
            let mut whole = Vec::new();
            for fails in 1..12 {
                let mut drive = Drive {
                    fails: Some(fails),
                    ..Drive::default()
                };
                if record(form, &mut drive).is_ok() {
                    break;
                }
                let (done, file) = mended(form, &drive.now);
                assert_eq!(done, !drive.safe.is_empty(), "{form:?}: {fails}");
                if let Some(safe) = drive.safe.last() {
                    assert!(file == mended(form, safe).1, "{form:?}: {fails}");
                    whole.push(file);
                }
            }
            assert!(whole.last() == Some(&good.now) && whole.len() > 5);
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_is_still_recorded_is_left_alone() {
        let dir = Dir::new("open");
        let (mut film, ended) = begin(dir.plan(Form::Mp4), Box::new(|_| None)).unwrap();
        feed(0, 5, |kind, time, data| film.push(kind, time, data));
        assert!(finish_open(&dir.list(), noted(&dir.list())).is_empty());
        assert_eq!(noted(&dir.list()).len(), 1);
        film.end();
        assert!(ended.recv().unwrap().result.is_ok());
    }
}
