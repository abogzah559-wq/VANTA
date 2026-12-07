//! The instant replay: the last few minutes of encoded video and sound,
//! kept in segments of about half a minute — on the drive (the default,
//! light on memory) or in memory. Each new segment starts at a video key
//! frame; a segment is dropped once everything in it is older than the
//! replay's length, so a clip can always start on a key frame.

use crate::mp4::Mp4Writer;
use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A new segment is started at the first key frame after this long.
const SEGMENT: i64 = crate::protocol::SEGMENT_SECS as i64 * 10_000_000;

#[derive(Debug, Clone, Copy)]
struct Entry {
    time: i64,
    video: bool,
    key: bool,
    offset: u64,
    len: u32,
}

enum Store {
    /// Each packet on its own: a clip shares them with the ring, so
    /// saving one copies nothing while the capture waits.
    Memory {
        packets: Vec<Arc<[u8]>>,
        len: u64,
    },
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

    fn bytes(&self) -> u64 {
        match &self.store {
            Store::Memory { len, .. } | Store::Disk { len, .. } => *len,
        }
    }
}

impl Drop for Segment {
    fn drop(&mut self) {
        if let Store::Disk { path, .. } = &self.store {
            let _ = std::fs::remove_file(path);
        }
    }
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
    /// The most it may hold, bytes (a replay kept in memory).
    limit: Option<u64>,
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
            segments: VecDeque::new(),
            newest: 0,
            seq: 0,
        })
    }

    /// Never holds more than `bytes`: the oldest segments go first, so a
    /// busier picture than the bitrate allows for shortens the replay
    /// rather than taking more memory.
    #[must_use]
    pub fn limited(mut self, bytes: u64) -> Self {
        self.limit = Some(bytes);
        self
    }

    fn open_segment(&mut self, start: i64) -> io::Result<Segment> {
        self.seq += 1;
        let store = match &self.dir {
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
    /// before any video, is dropped.
    pub fn push(&mut self, video: bool, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        let rotate = match self.segments.back() {
            None => video && key,
            Some(seg) => video && key && time - seg.start >= SEGMENT,
        };
        if rotate {
            let seg = self.open_segment(time)?;
            self.segments.push_back(seg);
            // Drop a segment once the next one alone covers the replay.
            while self.segments.len() > 2 && time - self.segments[1].start >= self.keep {
                self.segments.pop_front();
            }
        }
        let Some(seg) = self.segments.back_mut() else {
            return Ok(());
        };
        let offset = seg.append(data)?;
        seg.index.push(Entry {
            time,
            video,
            key,
            offset,
            len: data.len() as u32,
        });
        self.newest = self.newest.max(time);
        if let Some(limit) = self.limit {
            while self.segments.len() > 1 && self.bytes() > limit {
                self.segments.pop_front();
            }
        }
        Ok(())
    }

    /// How much is kept, in bytes.
    pub fn bytes(&self) -> u64 {
        self.segments.iter().map(Segment::bytes).sum()
    }

    /// How far back the replay reaches now, 100 ns units.
    pub fn span(&self) -> i64 {
        self.segments
            .front()
            .map_or(0, |s| (self.newest - s.start).min(self.keep).max(0))
    }

    /// What a clip of the last `secs` seconds (at most the replay's
    /// length) is made of, starting at the key frame just before that
    /// point. Taken quickly: the clip is written from it afterwards
    /// without holding up the capture.
    pub fn snapshot(&mut self, secs: u32) -> io::Result<Snapshot> {
        let want = (i64::from(secs) * 10_000_000).min(self.keep);
        let from = self.newest - want;
        // The latest key frame at or before `from` (or the first one).
        let mut start = (0usize, 0usize);
        'find: for (si, seg) in self.segments.iter().enumerate() {
            for (ei, e) in seg.index.iter().enumerate() {
                if e.video && e.key {
                    if e.time > from {
                        break 'find;
                    }
                    start = (si, ei);
                }
            }
        }
        let mut parts = Vec::new();
        for (si, seg) in self.segments.iter_mut().enumerate().skip(start.0) {
            let first = if si == start.0 { start.1 } else { 0 };
            let entries: Vec<Entry> = seg.index[first..].to_vec();
            let Some(head) = entries.first() else {
                continue;
            };
            let chunk = match &mut seg.store {
                Store::Memory { packets, .. } => {
                    // Only the packets the clip needs, counted from the
                    // first of them; shared with the ring, not copied.
                    let base = head.offset;
                    let shared = packets[base as usize..].to_vec();
                    let entries = entries
                        .iter()
                        .map(|e| Entry {
                            offset: e.offset - base,
                            ..*e
                        })
                        .collect();
                    parts.push((Chunk::Packets(shared), entries));
                    continue;
                }
                Store::Disk { path, file, .. } => {
                    file.flush()?;
                    // Opened now, while the segment surely exists: a handle
                    // keeps reading even once the ring drops the file.
                    Chunk::File(File::open(&*path)?)
                }
            };
            parts.push((chunk, entries));
        }
        Ok(Snapshot { parts })
    }

    /// Writes the last `secs` seconds into `out` (see [`Ring::snapshot`]).
    pub fn save<W: Write + Seek>(&mut self, secs: u32, out: &mut Mp4Writer<W>) -> io::Result<()> {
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
    /// Writes the packets into `out`. A segment file removed meanwhile
    /// (the ring moved on) can still be read: it is gone once closed.
    pub fn write<W: Write + Seek>(&self, out: &mut Mp4Writer<W>) -> io::Result<()> {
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
                if e.video {
                    out.write_video(e.time, e.key, data)?;
                } else {
                    out.write_audio(e.time, data)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mp4::{AudioParams, VideoParams};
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
        for i in 0..secs * 30 {
            let t = i * 333_333;
            ring.push(true, t, i % 60 == 0, &frame(i % 60 == 0))
                .unwrap();
            ring.push(false, t, false, &[0x21, 0x10]).unwrap();
        }
    }

    fn writer() -> Mp4Writer<Cursor<Vec<u8>>> {
        Mp4Writer::new(
            Cursor::new(Vec::new()),
            VideoParams {
                width: 4,
                height: 4,
            },
            Some(AudioParams {
                sample_rate: 48_000,
                channels: 2,
            }),
        )
        .unwrap()
    }

    #[test]
    fn keeps_about_its_length_and_drops_older_segments() {
        let mut ring = Ring::new(None, 60).unwrap();
        fill(&mut ring, 300);
        // At most the replay plus one segment.
        assert!(ring.segments.len() <= 4, "{}", ring.segments.len());
        assert_eq!(ring.span(), 60 * 10_000_000);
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
        assert!((20.0..52.0).contains(&secs), "{secs}");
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
        /// starts on the last key frame at or before the point asked for
        /// and runs to the newest packet.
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
                ring.push(true, t, key, &frame(key)).unwrap();
                ring.push(false, t, false, &[0x21, 0x10]).unwrap();
            }
            let newest = (secs * fps - 1) * tick;
            let keep = i64::from(keep_secs) * 10_000_000;

            for seg in &ring.segments {
                let first = seg.index.first().expect("no empty segment");
                proptest::prop_assert!(first.video && first.key);
                proptest::prop_assert_eq!(first.time, seg.start);
            }
            let front = ring.segments.front().expect("something is kept").start;
            proptest::prop_assert!(
                newest - front <= keep + 2 * (SEGMENT + gop),
                "reaches {} back, window {}", newest - front, keep
            );
            proptest::prop_assert!(ring.span() <= keep);
            if let Some(bytes) = limit {
                proptest::prop_assert!(ring.segments.len() == 1 || ring.bytes() <= bytes);
            }

            let snap = ring.snapshot(clip_secs).unwrap();
            let entries: Vec<&Entry> = snap.parts.iter().flat_map(|(_, e)| e.iter()).collect();
            let first = entries.first().expect("a clip is never empty");
            proptest::prop_assert!(first.video && first.key, "a clip starts on a key frame");
            let from = newest - (i64::from(clip_secs) * 10_000_000).min(keep);
            // The last key frame still kept at or before the point asked
            // for, or the oldest one kept when the clip asks for more.
            let wanted = key_times
                .iter()
                .copied()
                .rfind(|t| *t >= front && *t <= from)
                .unwrap_or(front);
            proptest::prop_assert_eq!(first.time, wanted);
            proptest::prop_assert_eq!(entries.last().map(|e| e.time), Some(newest));
            proptest::prop_assert!(entries.windows(2).all(|w| w[0].time <= w[1].time));
        }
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
