//! The instant replay: the last few minutes of encoded video and sound,
//! kept in segments — a few seconds each in memory, so that what is held
//! stays the same, and half a minute on the drive, whose files are made
//! seldom. Each new segment starts at a video key frame; a segment is
//! dropped once everything in it is older than the replay's length, so a
//! clip can always start on a key frame.

use crate::film::{self, Takes};
use crate::protocol::{MEMORY_SEGMENT_SECS, SEGMENT_SECS};
use crate::stream::LATER;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A second, 100 ns units.
const SECOND: i64 = 10_000_000;

/// Two key frames are never so far apart: where there was no picture for so
/// long, a clip begins after that.
const FAR: i64 = 10 * SECOND;

/// How long a piece of sound is at most: an AAC frame at 48 kHz.
const PIECE: i64 = 213_334;

/// What a packet is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A frame of the video; a key frame needs none before it.
    Video { key: bool },
    /// A piece of this sound track.
    Sound(u8),
}

const KEY: Kind = Kind::Video { key: true };

#[derive(Debug, Clone, Copy)]
struct Entry {
    time: i64,
    kind: Kind,
    offset: u64,
    len: u32,
}

enum Store {
    /// Each packet on its own: a clip shares them with the ring, so
    /// saving one copies nothing while the capture waits.
    Memory { packets: Vec<Arc<[u8]>>, len: u64 },
    Disk {
        path: PathBuf,
        file: BufWriter<File>,
        len: u64,
    },
}

struct Segment {
    start: i64,
    store: Store,
    index: Vec<Entry>,
}

impl Segment {
    /// These of its packets, for a clip.
    fn part(&mut self, mut entries: Vec<Entry>) -> io::Result<(Chunk, Vec<Entry>)> {
        let chunk = match &mut self.store {
            Store::Memory { packets, .. } => {
                // Counted from the first of them; shared with the ring, not
                // copied.
                let shared = entries
                    .iter()
                    .filter_map(|e| packets.get(e.offset as usize))
                    .map(Arc::clone)
                    .collect();
                for (i, e) in entries.iter_mut().enumerate() {
                    e.offset = i as u64;
                }
                Chunk::Packets(shared)
            }
            Store::Disk { path, file, .. } => {
                file.flush()?;
                // Opened now, while the segment surely exists: a handle
                // keeps reading even once the ring drops the file.
                Chunk::File(File::open(&*path)?)
            }
        };
        Ok((chunk, entries))
    }

    fn append(&mut self, data: &[u8]) -> io::Result<u64> {
        match &mut self.store {
            Store::Memory { packets, len } => {
                // Its place is its number among the segment's packets.
                let at = packets.len() as u64;
                packets.push(Arc::from(data));
                *len += data.len() as u64;
                Ok(at)
            }
            Store::Disk { file, len, .. } => {
                let at = *len;
                file.write_all(data)?;
                *len += data.len() as u64;
                Ok(at)
            }
        }
    }

    /// Nothing more comes: what it did not need of its place is free.
    fn close(&mut self) -> io::Result<()> {
        if let Store::Disk { file, len, .. } = &mut self.store {
            file.flush()?;
            let _ = allocate(file.get_ref(), *len);
        }
        Ok(())
    }

    fn bytes(&self) -> u64 {
        match &self.store {
            Store::Memory { len, .. } | Store::Disk { len, .. } => *len,
        }
    }

    /// The first key frame after this long starts a new one: a little less
    /// than its length, as frames never come at whole seconds.
    fn long(&self) -> i64 {
        let secs = match self.store {
            Store::Memory { .. } => MEMORY_SEGMENT_SECS,
            Store::Disk { .. } => SEGMENT_SECS,
        };
        i64::from(secs) * SECOND - SECOND / 10
    }
}

impl Drop for Segment {
    fn drop(&mut self) {
        if let Store::Disk { path, .. } = &self.store {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Gives `file` a place of `bytes` on its drive; its length stays. Never
/// less than its length: the rest would be lost.
#[cfg(windows)]
#[allow(unsafe_code)]
fn allocate(file: &File, bytes: u64) -> io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{
        FileAllocationInfo, SetFileInformationByHandle, FILE_ALLOCATION_INFO,
    };
    let bytes = bytes.max(file.metadata()?.len());
    let info = FILE_ALLOCATION_INFO {
        AllocationSize: bytes as i64,
    };
    let size = std::mem::size_of_val(&info) as u32;
    // SAFETY: an open file, and a structure of the size said.
    unsafe {
        SetFileInformationByHandle(
            HANDLE(file.as_raw_handle()),
            FileAllocationInfo,
            std::ptr::from_ref(&info).cast(),
            size,
        )
    }?;
    Ok(())
}

#[cfg(not(windows))]
fn allocate(_: &File, _: u64) -> io::Result<()> {
    Ok(())
}

/// Whether the process `pid` is still running.
#[cfg(windows)]
#[allow(unsafe_code)]
fn process_alive(pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, STILL_ACTIVE};
    use windows::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // SAFETY: a handle opened here, read once and closed.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut code = 0u32;
        let alive = GetExitCodeProcess(h, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(h);
        alive
    }
}

#[cfg(not(windows))]
fn process_alive(_: u32) -> bool {
    false
}

/// The replay buffer.
pub struct Ring {
    /// Where segments go; `None` keeps them in memory.
    dir: Option<PathBuf>,
    /// How far back a clip reaches, 100 ns units.
    keep: i64,
    /// The most of it that may be in memory, bytes.
    limit: Option<u64>,
    /// About what a segment on the drive takes, bytes.
    piece: u64,
    /// How much is free on the drive of a file there.
    room: fn(&Path) -> Option<u64>,
    /// The sound that came before any picture.
    early: VecDeque<(Kind, i64, Vec<u8>)>,
    segments: VecDeque<Segment>,
    newest: i64,
    seq: u64,
}

impl Ring {
    /// A ring keeping `keep_secs` seconds, in files under `dir` (or in
    /// memory when `dir` is `None`). Old segment files left in `dir` by a
    /// run that ended without cleaning up are removed.
    pub fn new(dir: Option<&Path>, keep_secs: u32) -> io::Result<Self> {
        if let Some(dir) = dir {
            std::fs::create_dir_all(dir)?;
            // Only segments a capture that has ended left behind: another
            // one still running (a second copy of the app) keeps its own.
            for entry in std::fs::read_dir(dir)?.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let owner = name
                    .strip_prefix("replay-")
                    .and_then(|rest| rest.split('-').next())
                    .and_then(|pid| pid.parse::<u32>().ok());
                if let Some(pid) = owner {
                    if pid == std::process::id() || !process_alive(pid) {
                        let _ = std::fs::remove_file(entry.path());
                    }
                }
            }
        }
        Ok(Self {
            dir: dir.map(Path::to_path_buf),
            keep: i64::from(keep_secs.max(5)) * 10_000_000,
            limit: None,
            piece: 0,
            room: film::free,
            early: VecDeque::new(),
            segments: VecDeque::new(),
            newest: 0,
            seq: 0,
        })
    }

    /// Never holds more than `bytes` in memory: the oldest segments go
    /// first, so a busier picture than the bitrate allows for, or a drive
    /// that is nearly full, shortens the replay rather than taking more.
    #[must_use]
    pub fn limited(mut self, bytes: u64) -> Self {
        self.limit = Some(bytes);
        self
    }

    /// With `per_sec` bytes a second at the most, each file has its place on
    /// the drive from the start, in one piece as far as there is one: it
    /// does not grow bit by bit.
    #[must_use]
    pub fn allocated(mut self, per_sec: u64) -> Self {
        self.piece = per_sec * u64::from(SEGMENT_SECS);
        self
    }

    /// `next` takes over before the first picture, with the sound that came.
    pub fn go_on_in(&mut self, mut next: Self) {
        next.early = std::mem::take(&mut self.early);
        *self = next;
    }

    fn open_segment(&mut self, start: i64) -> io::Result<Segment> {
        self.seq += 1;
        // On a drive that is nearly full it goes on in memory.
        let full = |dir: &&PathBuf| {
            (self.room)(&dir.join("replay")).is_some_and(|free| free < film::LEAST_FREE)
        };
        let store = match self.dir.as_ref().filter(|dir| !full(dir)) {
            None => Store::Memory {
                packets: Vec::new(),
                len: 0,
            },
            Some(dir) => {
                let path = dir.join(format!("replay-{}-{}.bin", std::process::id(), self.seq));
                let file = OpenOptions::new()
                    .create(true)
                    .truncate(true)
                    .read(true)
                    .write(true)
                    .open(&path)?;
                // Where it cannot be had, the file grows as others do.
                let _ = allocate(&file, self.piece);
                Store::Disk {
                    path,
                    file: BufWriter::with_capacity(4 << 20, file),
                    len: 0,
                }
            }
        };
        Ok(Segment {
            start,
            store,
            index: Vec::new(),
        })
    }

    /// Adds one encoded packet. Video before the first key frame, and sound
    /// that ended before it, is dropped.
    ///
    /// # Errors
    ///
    /// When the drive takes nothing more (it was pulled out): what was on
    /// it is lost, and the replay goes on in memory from the next key frame.
    pub fn push(&mut self, kind: Kind, time: i64, data: &[u8]) -> io::Result<()> {
        let added = self.take(kind, time, data);
        if added.is_err() {
            self.segments.clear();
            self.dir = None;
        }
        added
    }

    fn take(&mut self, kind: Kind, time: i64, data: &[u8]) -> io::Result<()> {
        if self.segments.is_empty() && matches!(kind, Kind::Sound(_)) {
            while self.early.front().is_some_and(|e| e.1 < time - LATER) {
                self.early.pop_front();
            }
            self.early.push_back((kind, time, data.to_vec()));
            return Ok(());
        }
        self.add(kind, time, data)?;
        if !self.segments.is_empty() {
            for (kind, at, data) in std::mem::take(&mut self.early) {
                if at > time - PIECE {
                    self.add(kind, at, &data)?;
                }
            }
        }
        Ok(())
    }

    fn add(&mut self, kind: Kind, time: i64, data: &[u8]) -> io::Result<()> {
        let full = |seg: &Segment| time - seg.start >= seg.long();
        let rotate = kind == KEY && self.segments.back().is_none_or(full);
        if rotate {
            if let Some(last) = self.segments.back_mut() {
                last.close()?;
            }
            let seg = self.open_segment(time)?;
            self.segments.push_back(seg);
            // Drop a segment once the rest covers the replay; in memory,
            // whose segments are short, with one more before it: the sound
            // of a clip's first pictures came before them.
            let spare = match self.dir {
                None => 2,
                Some(_) => 1,
            };
            while self.segments.len() > 2 && time - self.segments[spare].start >= self.keep {
                self.segments.pop_front();
            }
        }
        let Some(seg) = self.segments.back_mut() else {
            return Ok(());
        };
        let offset = seg.append(data)?;
        seg.index.push(Entry {
            time,
            kind,
            offset,
            len: data.len() as u32,
        });
        self.newest = self.newest.max(time);
        if let Some(limit) = self.limit {
            while self.segments.len() > 1 && self.in_memory() > limit {
                self.segments.pop_front();
            }
        }
        Ok(())
    }

    fn in_memory(&self) -> u64 {
        let there = |s: &&Segment| matches!(s.store, Store::Memory { .. });
        self.segments.iter().filter(there).map(Segment::bytes).sum()
    }

    /// How much is kept, in bytes.
    pub fn bytes(&self) -> u64 {
        self.segments.iter().map(Segment::bytes).sum()
    }

    /// When the last key frame was.
    pub fn last_key(&self) -> Option<i64> {
        let index = &self.segments.back()?.index;
        index.iter().rfind(|e| e.kind == KEY).map(|e| e.time)
    }

    /// How far back the replay reaches now, 100 ns units.
    pub fn span(&self) -> i64 {
        self.segments
            .front()
            .map_or(0, |s| (self.newest - s.start).min(self.keep).max(0))
    }

    /// What a clip of the last `secs` seconds (at most the replay's
    /// length) is made of, starting at the key frame just before that
    /// point, or the first one after it where that one is far back. Taken
    /// quickly: the clip is written from it afterwards
    /// without holding up the capture.
    pub fn snapshot(&mut self, secs: u32) -> io::Result<Snapshot> {
        let want = (i64::from(secs) * 10_000_000).min(self.keep);
        let from = self.newest - want;
        // The latest key frame at or before `from` (or the first one).
        let mut start = (0usize, 0usize);
        'find: for (si, seg) in self.segments.iter().enumerate() {
            for (ei, e) in seg.index.iter().enumerate() {
                if e.kind == KEY {
                    if e.time > from {
                        let before = self.segments[start.0].index.get(start.1);
                        if before.is_some_and(|b| from - b.time > FAR) {
                            start = (si, ei);
                        }
                        break 'find;
                    }
                    start = (si, ei);
                }
            }
        }
        let Some(key) = self.segments.get(start.0).map(|s| s.index[start.1]) else {
            return Ok(self.first_sound());
        };
        let mut parts = vec![self.segments[start.0].part(vec![key])?];
        // The sound of its first pictures came before them.
        for si in start.0.saturating_sub(2)..=start.0 {
            let end = if si == start.0 { start.1 } else { usize::MAX };
            let index = &self.segments[si].index;
            let before = index[..end.min(index.len())].iter().rev();
            let mut sound: Vec<Entry> = before
                .take_while(|e| e.time > key.time - LATER)
                .filter(|e| matches!(e.kind, Kind::Sound(_)) && e.time > key.time - PIECE)
                .copied()
                .collect();
            sound.reverse();
            parts.push(self.segments[si].part(sound)?);
        }
        for (si, seg) in self.segments.iter_mut().enumerate().skip(start.0) {
            let first = if si == start.0 { start.1 + 1 } else { 0 };
            let entries = seg.index[first..].to_vec();
            parts.push(seg.part(entries)?);
        }
        parts.retain(|(_, entries)| !entries.is_empty());
        Ok(Snapshot { parts })
    }

    /// The sound that waits for the first picture: a recording that begins
    /// now waits for it too, and has the sound that belongs to it.
    fn first_sound(&self) -> Snapshot {
        let packets = self.early.iter().map(|(.., data)| Arc::from(&data[..]));
        let entries = (0..)
            .zip(&self.early)
            .map(|(offset, (kind, time, data))| Entry {
                time: *time,
                kind: *kind,
                offset,
                len: data.len() as u32,
            });
        let part = (Chunk::Packets(packets.collect()), entries.collect());
        Snapshot { parts: vec![part] }
    }

    /// Writes the last `secs` seconds into `out` (see [`Ring::snapshot`]).
    pub fn save(&mut self, secs: u32, out: &mut dyn Takes) -> io::Result<()> {
        self.snapshot(secs)?.write(out)
    }
}

enum Chunk {
    Packets(Vec<Arc<[u8]>>),
    File(File),
}

/// A clip's packets, taken from the ring.
pub struct Snapshot {
    parts: Vec<(Chunk, Vec<Entry>)>,
}

impl Snapshot {
    /// How much there is to write, in bytes.
    pub fn bytes(&self) -> u64 {
        let all = self.parts.iter().flat_map(|(_, entries)| entries);
        all.map(|e| u64::from(e.len)).sum()
    }

    /// Writes the packets into `out`. A segment file removed meanwhile
    /// (the ring moved on) can still be read: it is gone once closed.
    pub fn write(&self, out: &mut dyn Takes) -> io::Result<()> {
        let mut buf = Vec::new();
        for (chunk, entries) in &self.parts {
            for e in entries {
                let data: &[u8] = match chunk {
                    Chunk::Packets(packets) => match packets.get(e.offset as usize) {
                        Some(packet) => packet,
                        None => continue,
                    },
                    Chunk::File(file) => {
                        let mut file: &File = file;
                        file.seek(SeekFrom::Start(e.offset))?;
                        buf.resize(e.len as usize, 0);
                        file.read_exact(&mut buf)?;
                        &buf
                    }
                };
                match e.kind {
                    Kind::Video { key } => out.video(e.time, key, data)?,
                    Kind::Sound(track) => out.sound(track.into(), e.time, data)?,
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mp4::{AudioParams, Mp4Writer, VideoParams};

    /// An encoder may take longer than the sound does.
    #[test]
    fn a_clip_has_the_sound_that_came_before_its_first_picture() {
        const LONG: i64 = 213_333;
        for sooner in [0, 1_500_000, 4_000_000] {
            // Another ring takes over when the first picture's size is
            // known; it is shorter than what comes.
            let mut ring = Ring::new(None, 120).unwrap();
            let mut heard = 0;
            for i in 0..90 * 30 {
                let t = i * 333_333;
                while heard * LONG < t + sooner {
                    ring.push(Kind::Sound(0), heard * LONG, &[1]).unwrap();
                    heard += 1;
                }
                if i == 0 {
                    ring.go_on_in(Ring::new(None, 60).unwrap());
                }
                let key = i % 60 == 0;
                ring.push(Kind::Video { key }, t, &frame(key)).unwrap();
            }
            for secs in [1, 2, 31, 32, 45, 600] {
                let clip = ring.snapshot(secs).unwrap();
                let all: Vec<Entry> = clip.parts.iter().flat_map(|p| p.1.clone()).collect();
                assert_eq!(all[0].kind, KEY);
                let sound = all.iter().filter(|e| e.kind == Kind::Sound(0));
                let sound: Vec<i64> = sound.map(|e| e.time).collect();
                let first = all[0].time - sound[0];
                assert!((0..LONG).contains(&first), "{sooner}, {secs}: {first}");
                assert!(sound.windows(2).all(|w| w[1] - w[0] == LONG));
            }
        }
    }

    /// Nothing came for a while: none of that is in a clip that begins in it.
    #[test]
    fn a_clip_is_no_longer_than_asked_for_with_a_hole_before_it() {
        for dir in [
            None,
            Some(std::env::temp_dir().join(format!("ring-hole-{}", std::process::id()))),
        ] {
            let mut ring = Ring::new(dir.as_deref(), 300).unwrap();
            // A minute and a half, six minutes of nothing, a minute.
            let times = (0..90 * 30).chain(450 * 30..510 * 30);
            for n in times {
                let key = n % 60 == 0;
                let t = n * SECOND / 30;
                ring.push(Kind::Video { key }, t, &frame(key)).unwrap();
            }
            for (secs, long) in [(300, 60), (600, 60), (30, 30), (59, 60)] {
                let clip = ring.snapshot(secs).unwrap();
                let times: Vec<i64> = (clip.parts.iter())
                    .flat_map(|(_, entries)| entries.iter().map(|e| e.time))
                    .collect();
                let was = (times[times.len() - 1] - times[0]) as f64 / SECOND as f64;
                let more = was - f64::from(long);
                assert!((-0.1..=2.0).contains(&more), "{secs}: {was}");
            }
        }
    }

    /// A recording told to begin before the first picture is encoded.
    #[test]
    fn what_begins_before_the_first_picture_has_its_sound() {
        struct Heard(Vec<(Kind, i64)>);
        impl Takes for Heard {
            fn video(&mut self, time: i64, key: bool, _: &[u8]) -> io::Result<()> {
                self.0.push((Kind::Video { key }, time));
                Ok(())
            }
            fn sound(&mut self, track: usize, time: i64, _: &[u8]) -> io::Result<()> {
                self.0.push((Kind::Sound(track as u8), time));
                Ok(())
            }
        }
        let mut ring = Ring::new(None, 60).unwrap();
        let mut heard = Heard(Vec::new());
        ring.save(0, &mut heard).unwrap();
        assert!(heard.0.is_empty());
        for i in 0..4 {
            for track in 0..2 {
                ring.push(Kind::Sound(track), i * 213_333, &[1]).unwrap();
            }
        }
        ring.save(0, &mut heard).unwrap();
        let all = (0..8u8).map(|i| (Kind::Sound(i % 2), i64::from(i / 2) * 213_333));
        assert!(heard.0.into_iter().eq(all));
        // And the ring has it still.
        ring.push(KEY, 3 * 213_333, &frame(true)).unwrap();
        assert!(ring.snapshot(0).unwrap().bytes() > 2);
    }

    use std::io::Cursor;

    fn frame(key: bool) -> Vec<u8> {
        if key {
            vec![
                0, 0, 0, 1, 0x67, 100, 0, 40, 0, 0, 0, 1, 0x68, 0xEE, 0, 0, 0, 1, 0x65, 1, 2,
            ]
        } else {
            vec![0, 0, 0, 1, 0x41, 3, 4]
        }
    }

    /// `secs` seconds of 30 fps video with a key frame every 2 s, and sound.
    fn fill(ring: &mut Ring, secs: i64) {
        fill_from(ring, 0, secs);
    }

    fn fill_from(ring: &mut Ring, from: i64, secs: i64) {
        for i in from * 30..secs * 30 {
            let t = i * 333_333;
            let key = i % 60 == 0;
            ring.push(Kind::Video { key }, t, &frame(key)).unwrap();
            ring.push(Kind::Sound(0), t, &[0x21, 0x10]).unwrap();
        }
    }

    fn writer() -> Mp4Writer<Cursor<Vec<u8>>> {
        Mp4Writer::new(
            Cursor::new(Vec::new()),
            VideoParams {
                width: 4,
                height: 4,
                codec: Default::default(),
                colour: Default::default(),
            },
            &[AudioParams {
                name: "Mix",
                sample_rate: 48_000,
                channels: 2,
            }],
        )
        .unwrap()
    }

    #[test]
    fn keeps_about_its_length_and_drops_older_segments() {
        let mut ring = Ring::new(None, 60).unwrap();
        fill(&mut ring, 300);
        // At most the replay plus three segments.
        let first = ring.segments[0].start;
        assert!(ring.newest - first <= 72 * SECOND);
        assert_eq!(ring.span(), 60 * SECOND);
    }

    #[test]
    fn a_clip_starts_on_a_key_frame_and_lasts_what_was_asked() {
        let mut ring = Ring::new(None, 120).unwrap();
        fill(&mut ring, 200);
        let mut w = writer();
        ring.save(30, &mut w).unwrap();
        let secs = w.video_duration() as f64 / 1e7;
        // From the key frame at or before 30 s back: 30-32 s.
        assert!((30.0..32.1).contains(&secs), "{secs}");
        assert!(w.finish().is_ok());
    }

    #[test]
    fn a_clip_longer_than_kept_is_all_there_is() {
        let mut ring = Ring::new(None, 20).unwrap();
        fill(&mut ring, 100);
        let mut w = writer();
        ring.save(600, &mut w).unwrap();
        let secs = w.video_duration() as f64 / 1e7;
        assert!((20.0..22.1).contains(&secs), "{secs}");
    }

    /// What is held, once the replay is full, is the same at any time: the
    /// memory does not go up and down by a tenth all the while.
    #[test]
    fn a_full_replay_in_memory_stays_as_large() {
        let mut ring = Ring::new(None, 180).unwrap();
        fill(&mut ring, 200);
        let (mut least, mut most) = (u64::MAX, 0);
        for s in (200..320).step_by(1) {
            fill_from(&mut ring, s, s + 1);
            least = least.min(ring.bytes());
            most = most.max(ring.bytes());
        }
        assert!(most * 100 <= least * 103, "{least} to {most}");
    }

    #[test]
    fn a_limited_ring_drops_its_oldest_segments() {
        // 30 fps of 7- and 21-byte frames plus sound: about 280 bytes a
        // second, so 40 KB hold a little over two minutes.
        let mut ring = Ring::new(None, 1200).unwrap().limited(40_000);
        fill(&mut ring, 900);
        assert!(ring.bytes() <= 40_000, "{}", ring.bytes());
        assert!(ring.span() >= 60 * 10_000_000, "{}", ring.span());
        // What is left still starts on a key frame.
        let mut w = writer();
        ring.save(1200, &mut w).unwrap();
        assert!(w.finish().is_ok());
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(64))]

        /// At any frame rate, key frame spacing, length and memory limit:
        /// every segment starts on a key frame, the ring never reaches
        /// further back than its window plus the segments being filled,
        /// a limited ring stays under its limit, and a clip of any length
        /// starts on the last key frame at or before the point asked for,
        /// or on the first one after it where that one is far back, and
        /// runs to the newest packet.
        #[test]
        fn the_ring_keeps_its_window_and_a_clip_starts_on_a_key_frame(
            keep_secs in 5u32..90,
            fps in 10i64..=60,
            key_every in 15i64..=240,
            secs in 1i64..200,
            clip_secs in 1u32..300,
            limit in proptest::option::of(2_000u64..60_000),
        ) {
            let mut ring = Ring::new(None, keep_secs).unwrap();
            if let Some(bytes) = limit {
                ring = ring.limited(bytes);
            }
            let tick = 10_000_000 / fps;
            let gop = key_every * tick;
            let mut key_times = Vec::new();
            for i in 0..secs * fps {
                let t = i * tick;
                let key = i % key_every == 0;
                if key {
                    key_times.push(t);
                }
                ring.push(Kind::Video { key }, t, &frame(key)).unwrap();
                ring.push(Kind::Sound(0), t, &[0x21, 0x10]).unwrap();
            }
            let newest = (secs * fps - 1) * tick;
            let keep = i64::from(keep_secs) * 10_000_000;

            for seg in &ring.segments {
                let first = seg.index.first().expect("no empty segment");
                proptest::prop_assert_eq!(first.kind, KEY);
                proptest::prop_assert_eq!(first.time, seg.start);
            }
            let front = ring.segments.front().expect("something is kept").start;
            proptest::prop_assert!(
                newest - front <= keep + 3 * (4 * SECOND + gop),
                "reaches {} back, window {}", newest - front, keep
            );
            proptest::prop_assert!(ring.span() <= keep);
            if let Some(bytes) = limit {
                proptest::prop_assert!(ring.segments.len() == 1 || ring.bytes() <= bytes);
            }

            let snap = ring.snapshot(clip_secs).unwrap();
            let entries: Vec<&Entry> = snap.parts.iter().flat_map(|(_, e)| e.iter()).collect();
            let first = entries.first().expect("a clip is never empty");
            proptest::prop_assert!(first.kind == KEY, "a clip starts on a key frame");
            let from = newest - (i64::from(clip_secs) * 10_000_000).min(keep);
            // The last key frame still kept at or before the point asked
            // for, or the oldest one kept when the clip asks for more; not
            // one far back while another comes after that point.
            let before = key_times
                .iter()
                .copied()
                .rfind(|t| *t >= front && *t <= from)
                .unwrap_or(front);
            let after = key_times.iter().copied().find(|t| *t > from);
            let wanted = after.filter(|_| from - before > FAR).unwrap_or(before);
            proptest::prop_assert_eq!(first.time, wanted);
            proptest::prop_assert_eq!(entries.last().map(|e| e.time), Some(newest));
            // Each in its own order, none twice.
            for sound in [false, true] {
                let one = entries
                    .iter()
                    .filter(|e| matches!(e.kind, Kind::Sound(_)) == sound);
                let times: Vec<i64> = one.map(|e| e.time).collect();
                proptest::prop_assert!(times.windows(2).all(|w| w[0] < w[1]));
            }
        }
    }

    /// Whatever else fills the drive meanwhile.
    #[test]
    fn a_replay_leaves_a_drive_that_is_nearly_full() {
        let dir = std::env::temp_dir().join(format!("ring-full-{}", std::process::id()));
        let mut ring = Ring::new(Some(&dir), 600).unwrap().limited(20_000);
        fill(&mut ring, 100);
        let on_disk = std::fs::read_dir(&dir).unwrap().count();
        assert!(on_disk > 2 && ring.in_memory() == 0);
        ring.room = |_| Some(film::LEAST_FREE - 1);
        fill_from(&mut ring, 100, 500);
        assert!(ring.in_memory() > 5_000 && ring.in_memory() <= 20_000);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let mut w = writer();
        ring.save(600, &mut w).unwrap();
        assert!(w.finish().is_ok());
        let _ = std::fs::remove_dir(&dir);
    }

    /// Its folder is gone from one moment to the next.
    #[test]
    fn a_replay_whose_drive_is_pulled_out_goes_on_in_memory() {
        let dir = std::env::temp_dir().join(format!("ring-gone-{}", std::process::id()));
        let mut ring = Ring::new(Some(&dir), 600).unwrap().limited(1 << 20);
        fill(&mut ring, 40);
        std::fs::remove_dir_all(&dir).unwrap();
        let mut failed = 0;
        for i in 40 * 30..160 * 30 {
            let key = i % 60 == 0;
            let kind = Kind::Video { key };
            failed += u32::from(ring.push(kind, i * 333_333, &frame(key)).is_err());
        }
        assert_eq!(failed, 1, "said once");
        assert!(ring.in_memory() > 5_000);
        let mut w = writer();
        ring.save(600, &mut w).unwrap();
        assert!(w.finish().is_ok());
        assert!(ring.span() > 60 * 10_000_000);
    }

    /// How much of the drive a file has.
    #[cfg(windows)]
    #[allow(unsafe_code)]
    fn place_of(path: &Path) -> i64 {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::Storage::FileSystem::{
            FileStandardInfo, GetFileInformationByHandleEx, FILE_STANDARD_INFO,
        };
        let file = File::open(path).unwrap();
        let mut info = FILE_STANDARD_INFO::default();
        let size = std::mem::size_of_val(&info) as u32;
        // SAFETY: an open file, and a structure of the size said.
        unsafe {
            GetFileInformationByHandleEx(
                HANDLE(file.as_raw_handle()),
                FileStandardInfo,
                (&raw mut info).cast(),
                size,
            )
        }
        .unwrap();
        info.AllocationSize
    }

    #[test]
    #[cfg(windows)]
    fn a_segment_has_its_place_on_the_drive_from_the_start_and_gives_back_the_rest() {
        let dir = std::env::temp_dir().join(format!("ring-place-{}", std::process::id()));
        let per_sec = 200_000;
        let mut ring = Ring::new(Some(&dir), 120).unwrap().allocated(per_sec);
        fill(&mut ring, 45);
        let file = |n: u32| dir.join(format!("replay-{}-{n}.bin", std::process::id()));
        let whole = i64::from(SEGMENT_SECS) * per_sec as i64;
        let (first, second) = (place_of(&file(1)), place_of(&file(2)));
        assert!(first < 100_000, "closed: {first}");
        assert!(second >= whole, "being written: {second}");
        let mut w = writer();
        ring.save(120, &mut w).unwrap();
        assert!(w.finish().is_ok());
        drop(ring);
        let _ = std::fs::remove_dir(&dir);
    }

    #[test]
    fn the_last_key_frame_is_known() {
        let mut ring = Ring::new(None, 120).unwrap();
        assert_eq!(ring.last_key(), None);
        fill(&mut ring, 35);
        assert_eq!(ring.last_key(), Some(34 * 30 * 333_333));
    }

    #[test]
    fn segments_on_disk_are_removed() {
        let dir = std::env::temp_dir().join(format!("ring-test-{}", std::process::id()));
        {
            let mut ring = Ring::new(Some(&dir), 40).unwrap();
            fill(&mut ring, 150);
            let mut w = writer();
            ring.save(10, &mut w).unwrap();
            assert!(w.finish().is_ok());
            assert!(std::fs::read_dir(&dir).unwrap().count() <= 4);
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir(&dir);
    }
}
