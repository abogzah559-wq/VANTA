//! A small MP4 writer for what the capture makes: one video track (H.264,
//! HEVC or AV1) and any number of AAC-LC sound tracks.
//!
//! A recording can end at any moment: a crash, no power, a full drive. So it
//! is written in fragments of about two seconds, each with its own index
//! (`moof`), and what was written plays whatever comes after. One that ends
//! as it should gets one index for all of it (`moov`), and its fragments
//! become plain data: from then on it is an MP4 like any other.

use crate::codec::Codec;
use crate::stream::{self, bad, Early, Heads, AAC_FRAME};
pub use crate::stream::{AudioParams, Colour, Light, VideoParams};
use index::{boxed, full, word};
use std::io::{self, Seek, SeekFrom, Write};

mod index;
mod mend;
mod read;

pub use mend::{is_empty, mend};
pub(crate) use read::index_of;

/// Video track timescale (ticks a second).
const VIDEO_SCALE: u64 = 90_000;

/// A fragment ends at the first key frame after this long, so that each
/// begins with one,
const FRAGMENT: u64 = VIDEO_SCALE;
/// and at any frame after this long.
const LONGEST: u64 = VIDEO_SCALE * 22 / 10;
/// Sound that no picture comes for (a window made small) waits so many
/// milliseconds at most: what waits is lost with the power.
const ALONE: u64 = 4400;

/// The room before the data: a box to skip while the recording runs, then
/// the head of all the data there is.
const ROOM: u64 = 16;

/// How long a picture is shown that is the only one.
const LONE: u32 = 3000;

/// A sample that can be shown without the ones before it, and one that
/// cannot, as fragments say it.
const KEY: u32 = 0x0200_0000;
const OTHER: u32 = 0x0101_0000;

/// Where every sample of a track is, and when.
#[derive(Default)]
struct Table {
    /// Each sample's start, in the track's timescale, from the clip's start.
    times: Vec<u64>,
    sizes: Vec<u32>,
    /// Where the samples of each fragment are, and how many.
    chunks: Vec<(u64, u32)>,
    /// 1-based numbers of the key samples (video only).
    keys: Vec<u32>,
    /// How long a sample lasts that is the only one.
    one: u32,
}

impl Table {
    fn new(one: u32) -> Self {
        Self {
            one,
            ..Self::default()
        }
    }

    /// Run-length coded sample durations (`stts`): each sample lasts until
    /// the next; the last as long as the one before it, or `one`.
    fn durations(&self) -> Vec<(u32, u32)> {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let n = self.times.len();
        for i in 0..n {
            let d = if i + 1 < n {
                self.times[i + 1].saturating_sub(self.times[i]).max(1) as u32
            } else if n > 1 {
                self.times[n - 1].saturating_sub(self.times[n - 2]).max(1) as u32
            } else {
                self.one
            };
            match runs.last_mut() {
                Some((count, dur)) if *dur == d => *count += 1,
                _ => runs.push((1, d)),
            }
        }
        runs
    }

    fn duration(&self) -> u64 {
        self.durations()
            .iter()
            .map(|&(c, d)| u64::from(c) * u64::from(d))
            .sum()
    }
}

/// A track, and what of it waits for its fragment.
#[derive(Default)]
struct Track {
    table: Table,
    /// How long after the clip's start the first sample belongs, in the
    /// track's timescale; less than zero: that much of it comes before.
    after: i64,
    early: Early,
    /// The samples that wait, and how many are written.
    waits: Vec<u8>,
    written: usize,
}

impl Track {
    fn new(one: u32) -> Self {
        Self {
            table: Table::new(one),
            ..Self::default()
        }
    }

    fn add(&mut self, time: u64, sample: &[u8]) {
        self.table.times.push(time);
        self.table.sizes.push(sample.len() as u32);
        self.waits.extend_from_slice(sample);
    }

    /// Whether any sample waits for its fragment.
    fn waiting(&self) -> bool {
        self.written < self.table.times.len()
    }
}

/// Writes one MP4 file.
pub struct Mp4Writer<W: Write + Seek> {
    pub(crate) out: W,
    video: VideoParams,
    audio: Vec<(AudioParams, Track)>,
    heads: Heads,
    v: Track,
    /// The first video sample's time (100 ns): the clip's zero.
    start: Option<i64>,
    /// Where the data begins, and where the next goes.
    data_at: u64,
    pos: u64,
    /// What a player must know, as it was written before the first fragment,
    /// and how many of these there are.
    init: Vec<u8>,
    fragments: u32,
    /// The marked moments, against the first picture's (100 ns).
    marks: Vec<i64>,
}

impl<W: Write + Seek> Mp4Writer<W> {
    pub fn new(mut out: W, video: VideoParams, audio: &[AudioParams]) -> io::Result<Self> {
        let mut head = Vec::new();
        let own = match video.codec {
            Codec::H264 => b"avc1",
            Codec::Hevc => b"iso4",
            Codec::Av1 => b"av01",
        };
        boxed(&mut head, b"ftyp", |b| {
            b.extend_from_slice(b"isom");
            b.extend_from_slice(&512u32.to_be_bytes());
            for brand in [b"isom", b"iso2", b"iso6", own, b"mp41"] {
                b.extend_from_slice(brand);
            }
        });
        let data_at = head.len() as u64;
        boxed(&mut head, b"free", |b| b.extend_from_slice(&[0; 8]));
        out.write_all(&head)?;
        Ok(Self {
            out,
            video,
            audio: audio
                .iter()
                .map(|a| (a.clone(), Track::new(AAC_FRAME)))
                .collect(),
            heads: Heads::default(),
            v: Track::new(LONE),
            start: None,
            data_at,
            pos: data_at + ROOM,
            init: Vec::new(),
            fragments: 0,
            marks: Vec::new(),
        })
    }

    /// Adds one encoded video frame. Frames before the first key frame are
    /// dropped: nothing could decode them.
    pub fn write_video(&mut self, time: i64, key: bool, data: &[u8]) -> io::Result<()> {
        if self.start.is_none() && !key {
            return Ok(());
        }
        let sample = stream::sample(self.video.codec, data, &mut self.heads);
        if sample.is_empty() {
            return Ok(());
        }
        let first = self.start.is_none();
        let start = *self.start.get_or_insert(time);
        let t = (time - start).max(0) as u64 * VIDEO_SCALE / 10_000_000;
        // Never back in time (a stray timestamp would make a negative duration).
        let t = t.max(self.v.table.times.last().map_or(0, |&l| l + 1));
        let long = self
            .v
            .table
            .times
            .get(self.v.written)
            .map_or(0, |from| t - from);
        if long >= LONGEST || key && long >= FRAGMENT {
            self.fragment(Some(t))?;
        }
        self.v.add(t, &sample);
        if key {
            self.v.table.keys.push(self.v.table.times.len() as u32);
        }
        if first {
            for track in 0..self.audio.len() {
                let early = std::mem::take(&mut self.audio[track].1.early);
                for (time, frame) in early.0 {
                    self.write_audio(track, time, &frame)?;
                }
            }
        }
        Ok(())
    }

    /// Adds one raw AAC frame (no ADTS header) to the sound track number
    /// `track`; its own sound begins at `time`. The first one kept is the
    /// nearest to the first video frame; how far from it is written down,
    /// and is little even for a player that does not read it.
    pub fn write_audio(&mut self, track: usize, time: i64, frame: &[u8]) -> io::Result<()> {
        let Some((audio, a)) = self.audio.get_mut(track) else {
            return Ok(());
        };
        let Some(start) = self.start else {
            a.early.add(time, frame);
            return Ok(());
        };
        let rate = i64::from(audio.sample_rate);
        let after = (time - start) * rate / 10_000_000;
        let first = a.table.times.is_empty();
        if frame.is_empty() || first && after < -i64::from(AAC_FRAME / 2) {
            return Ok(());
        }
        if first {
            a.after = after;
        }
        // AAC frames follow each other without gaps.
        a.add(a.table.times.len() as u64 * u64::from(AAC_FRAME), frame);
        let waiting = (a.table.times.len() - a.written) as u64 * u64::from(AAC_FRAME);
        if waiting * 1000 >= ALONE * rate as u64 {
            self.fragment(None)?;
        }
        Ok(())
    }

    /// A chapter begins here. It is in the file once that is finished.
    pub fn mark(&mut self, time: i64) {
        self.marks.extend(self.start.map(|start| time - start));
    }

    /// How long the video written so far runs, in 100 ns units.
    pub fn video_duration(&self) -> i64 {
        (self.v.table.duration() * 10_000_000 / VIDEO_SCALE) as i64
    }

    /// Makes what a player must know, from what is known now.
    fn open(&mut self) -> io::Result<()> {
        let config = stream::config(&self.video, &self.heads)
            .ok_or_else(|| bad("the video does not say what it is"))?;
        let sounds: Vec<_> = self.audio.iter().map(|(p, a)| (p, a.after)).collect();
        self.init = index::open(&self.video, &config, &sounds);
        Ok(())
    }

    /// Writes what waits as one fragment; the picture after it is at `next`.
    fn fragment(&mut self, next: Option<u64>) -> io::Result<()> {
        let mut out = Vec::new();
        if self.fragments == 0 {
            self.open()?;
            boxed(&mut out, b"moov", |b| b.extend_from_slice(&self.init));
        }
        self.fragments += 1;
        let moof_at = out.len();
        let mut places = Vec::new();
        boxed(&mut out, b"moof", |b| {
            full(b, b"mfhd", 0, 0, |b| word(b, self.fragments));
            if self.v.waiting() {
                places.push(traf(b, 1, &self.v, None, next));
            }
            for (i, (_, a)) in self.audio.iter().enumerate() {
                if a.waiting() {
                    places.push(traf(b, 2 + i as u32, a, Some(AAC_FRAME), None));
                }
            }
        });
        // Each part of the index says how far its data is from the index.
        let mut at = out.len() - moof_at + 8;
        let mut places = places.into_iter();
        let tracks = std::iter::once(&mut self.v).chain(self.audio.iter_mut().map(|(_, a)| a));
        let mut data = Vec::new();
        for track in tracks.filter(|t| t.waiting()) {
            if let Some(place) = places.next() {
                out[place..place + 4].copy_from_slice(&(at as u32).to_be_bytes());
            }
            let place = self.pos + (moof_at + at) as u64;
            let count = track.table.times.len() - track.written;
            track.table.chunks.push((place, count as u32));
            track.written += count;
            at += track.waits.len();
            data.append(&mut track.waits);
        }
        word(&mut out, data.len() as u32 + 8);
        out.extend_from_slice(b"mdat");
        out.append(&mut data);
        self.out.write_all(&out)?;
        // Up to here it is safe.
        self.out.flush()?;
        self.pos += out.len() as u64;
        Ok(())
    }

    /// Writes the index and returns the output. A file without a single
    /// video frame (or without what describes the video) is an error.
    pub fn finish(mut self) -> io::Result<W> {
        if self.v.table.times.is_empty() {
            return Err(bad("no video key frame was written"));
        }
        if self.v.waiting() || self.audio.iter().any(|(_, a)| a.waiting()) {
            self.fragment(None)?;
        }
        // A sound that began after the first fragment has its place now.
        self.open()?;
        let sounds = self.audio.iter().map(|(_, a)| &a.table);
        let tables: Vec<_> = (1..)
            .zip(std::iter::once(&self.v.table).chain(sounds))
            .collect();
        let known = (self.init.as_slice(), self.marks.as_slice());
        whole(&mut self.out, self.data_at, self.pos, known, &tables)?;
        Ok(self.out)
    }
}

/// Makes one MP4 of the fragments between `data_at` and `end`: writes the
/// index after them and then, once that is on the drive, the head of all the
/// data in one write. `known`: what was written before the first fragment,
/// and the marked moments.
fn whole<W: Write + Seek>(
    out: &mut W,
    data_at: u64,
    end: u64,
    known: (&[u8], &[i64]),
    tables: &[(u32, &Table)],
) -> io::Result<()> {
    let index = index::close(known.0, tables, known.1)
        .ok_or_else(|| bad("the file has no index of ours"))?;
    out.seek(SeekFrom::Start(end))?;
    out.write_all(&index)?;
    out.flush()?;
    let mut head = Vec::new();
    word(&mut head, 1);
    head.extend_from_slice(b"mdat");
    head.extend_from_slice(&(end - data_at).to_be_bytes());
    out.seek(SeekFrom::Start(data_at))?;
    out.write_all(&head)?;
    out.flush()
}

/// What a fragment has of track `id`: the samples that wait. `each`: how
/// long every one of them lasts (sound); else each until the next, the last
/// until `next`. Gives where the place of their data is to be written.
fn traf(b: &mut Vec<u8>, id: u32, t: &Track, each: Option<u32>, next: Option<u64>) -> usize {
    let mut place = 0;
    let (times, from) = (&t.table.times, t.written);
    boxed(b, b"traf", |b| {
        // Places are counted from the fragment's beginning.
        let own = if each.is_some() { 0x28 } else { 0 };
        full(b, b"tfhd", 0, 0x02_0000 | own, |b| {
            word(b, id);
            if let Some(long) = each {
                word(b, long);
                word(b, KEY);
            }
        });
        full(b, b"tfdt", 1, 0, |b| {
            b.extend_from_slice(&times[from].to_be_bytes());
        });
        let says = if each.is_some() { 0x201 } else { 0x701 };
        full(b, b"trun", 0, says, |b| {
            word(b, (times.len() - from) as u32);
            place = b.len();
            word(b, 0);
            for i in from..times.len() {
                if each.is_none() {
                    let after = times.get(i + 1).copied().or(next);
                    let before = i
                        .checked_sub(1)
                        .map_or(u64::from(LONE), |p| times[i] - times[p]);
                    word(b, after.map_or(before, |a| a - times[i]) as u32);
                }
                word(b, t.table.sizes[i]);
                if each.is_none() {
                    let key = t.table.keys.binary_search(&(i as u32 + 1)).is_ok();
                    word(b, if key { KEY } else { OTHER });
                }
            }
        });
    });
    place
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const SOUND: AudioParams = AudioParams {
        name: "Mix",
        sample_rate: 48_000,
        channels: 2,
    };

    fn params(codec: Codec, colour: Colour) -> VideoParams {
        VideoParams {
            width: 1920,
            height: 1080,
            codec,
            colour,
        }
    }

    /// What follows a box's name, up to its end.
    fn inside<'a>(file: &'a [u8], name: &[u8; 4]) -> &'a [u8] {
        let at = file.windows(4).position(|w| w == name).unwrap();
        let size = u32::from_be_bytes(file[at - 4..at].try_into().unwrap()) as usize;
        &file[at + 4..at - 4 + size]
    }

    /// The data of track number `i` in the finished file, from its first
    /// sample on.
    fn data(file: &[u8], i: usize) -> &[u8] {
        let places = every(file, b"co64")[i];
        &file[u64::from_be_bytes(places[8..16].try_into().unwrap()) as usize..]
    }

    const LIGHT: Light = Light {
        primaries: [
            (0.708, 0.292),
            (0.17, 0.797),
            (0.131, 0.046),
            (0.3127, 0.329),
        ],
        least: 0.005,
        most: 1000.0,
        whole: 400.0,
    };

    #[test]
    fn hevc_says_what_it_is() {
        // Main 10, level 4.1, one layer. The third zero byte of a run is
        // followed by a 3 that is not the stream's own.
        let vps = [0x40, 0x01, 0x0C, 0x01];
        let sps = [
            0x42, 0x01, 0x01, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0xB0, 0x00, 0x00, 0x03, 0x00,
            0x00, 0x03, 0x00, 0x7B, 0xA0, 0x03,
        ];
        let pps = [0x44, 0x01, 0xC1];
        let idr = [0x26, 0x01, 0xAF, 0x11];
        let mut key = Vec::new();
        for nal in [&[0x46, 0x01, 0x50][..], &vps, &sps, &pps, &idr] {
            key.extend_from_slice(&[0, 0, 0, 1]);
            key.extend_from_slice(nal);
        }
        let mut w = Mp4Writer::new(
            Cursor::new(Vec::new()),
            params(Codec::Hevc, Colour::Hdr(LIGHT)),
            &[],
        )
        .unwrap();
        w.write_video(0, true, &key).unwrap();
        let file = w.finish().unwrap().into_inner();
        // The frame alone, with its length before it.
        assert_eq!(data(&file, 0)[..8], [0, 0, 0, 4, 0x26, 0x01, 0xAF, 0x11]);
        assert!(file.windows(4).any(|w| w == b"hvc1"));
        let config = inside(&file, b"hvcC");
        assert_eq!(config[0], 1);
        assert_eq!(
            config[1..13],
            [0x02, 0x20, 0, 0, 0, 0xB0, 0, 0, 0, 0, 0, 0x7B]
        );
        assert_eq!(
            config[13..23],
            [0xF0, 0, 0xFC, 0xFD, 0xFA, 0xFA, 0, 0, 0x0F, 3]
        );
        let sets = [&vps[..], &sps, &pps]
            .iter()
            .zip([0xA0u8, 0xA1, 0xA2])
            .flat_map(|(s, kind)| {
                let mut one = vec![kind, 0, 1, 0, s.len() as u8];
                one.extend_from_slice(s);
                one
            })
            .collect::<Vec<u8>>();
        assert_eq!(config[23..], sets);
        // HDR10, and the light it was made in.
        assert_eq!(inside(&file, b"colr"), b"nclx\0\x09\0\x10\0\x09\0");
        let mdcv = inside(&file, b"mdcv");
        let shorts: Vec<u16> = mdcv[..16]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(
            shorts,
            [8500, 39850, 6550, 2300, 35400, 14600, 15635, 16450]
        );
        assert_eq!(mdcv[16..], [0, 0x98, 0x96, 0x80, 0, 0, 0, 50]);
        assert_eq!(inside(&file, b"clli"), [0x03, 0xE8, 0x01, 0x90]);
    }

    #[test]
    fn av1_says_what_it_is() {
        // A delimiter, a sequence header (main profile, level 4.1 with 9 as
        // its number, high tier), a frame.
        let bits = "000 0 0 0 0 00000 000000000000 01001 1 0000000";
        let mut payload = Vec::new();
        let mut byte = String::new();
        for c in bits.chars().filter(|c| *c != ' ') {
            byte.push(c);
            if byte.len() == 8 {
                payload.push(u8::from_str_radix(&byte, 2).unwrap());
                byte.clear();
            }
        }
        let mut sequence = vec![0x0A, payload.len() as u8];
        sequence.extend_from_slice(&payload);
        let frame = [0x32, 0x03, 0x10, 0x20, 0x30];
        let mut key = vec![0x12, 0x00];
        key.extend_from_slice(&sequence);
        key.extend_from_slice(&frame);
        let mut w = Mp4Writer::new(
            Cursor::new(Vec::new()),
            params(Codec::Av1, Colour::Sdr),
            &[],
        )
        .unwrap();
        w.write_video(0, true, &key).unwrap();
        // One that says no size of its own runs to the end.
        w.write_video(166_667, false, &[0x12, 0x00, 0x30, 0x55, 0x66])
            .unwrap();
        let file = w.finish().unwrap().into_inner();
        let mut stored = sequence.clone();
        stored.extend_from_slice(&frame);
        stored.extend_from_slice(&[0x30, 0x55, 0x66]);
        assert_eq!(data(&file, 0)[..stored.len()], stored);
        let config = inside(&file, b"av1C");
        assert_eq!(config[..4], [0x81, 9, 0b1000_1100, 0]);
        assert_eq!(config[4..], sequence);
        assert_eq!(inside(&file, b"colr"), b"nclx\0\x01\0\x01\0\x01\0");
        assert!(!file.windows(4).any(|w| w == b"mdcv"));
    }

    #[test]
    fn a_video_that_does_not_say_what_it_is_is_an_error() {
        for codec in Codec::ALL {
            let mut w =
                Mp4Writer::new(Cursor::new(Vec::new()), params(codec, Colour::Sdr), &[]).unwrap();
            let frame: &[u8] = match codec {
                Codec::Av1 => &[0x32, 0x02, 1, 2],
                _ => &[0, 0, 1, 0x26, 0x01, 0xAF],
            };
            w.write_video(0, true, frame).unwrap();
            assert!(w.finish().is_err(), "{codec:?}");
        }
    }

    proptest::proptest! {
        /// Bytes that are no video end in an error or a file, never in a
        /// crash.
        #[test]
        fn any_bytes_are_taken(
            codec in proptest::sample::select(Codec::ALL.to_vec()),
            frames in proptest::collection::vec(
                proptest::collection::vec(proptest::num::u8::ANY, 0..64), 0..6),
        ) {
            let mut w =
                Mp4Writer::new(Cursor::new(Vec::new()), params(codec, Colour::Sdr), &[]).unwrap();
            for (i, f) in frames.iter().enumerate() {
                w.write_video(i as i64 * 166_667, true, f).unwrap();
            }
            let _ = w.finish();
        }
    }

    fn frame(key: bool) -> Vec<u8> {
        let mut f = Vec::new();
        if key {
            f.extend_from_slice(&[0, 0, 0, 1, 0x67, 100, 0, 40, 0xAC]);
            f.extend_from_slice(&[0, 0, 0, 1, 0x68, 0xEE, 0x3C, 0x80]);
            f.extend_from_slice(&[0, 0, 0, 1, 0x65, 0x88, 0x84]);
        } else {
            f.extend_from_slice(&[0, 0, 0, 1, 0x41, 0x9A, 0x02]);
        }
        f
    }

    #[test]
    fn a_file_has_its_boxes_and_sizes() {
        let mut w = Mp4Writer::new(
            Cursor::new(Vec::new()),
            params(Codec::H264, Colour::Sdr),
            &[SOUND],
        )
        .unwrap();
        // A delta frame before any key frame is dropped.
        w.write_video(0, false, &frame(false)).unwrap();
        for i in 0..120i64 {
            w.write_video(1_000_000 + i * 166_667, i % 60 == 0, &frame(i % 60 == 0))
                .unwrap();
        }
        for i in 0..90i64 {
            w.write_audio(0, 1_000_000 + i * 213_333, &[0x21, 0x10, 0x05])
                .unwrap();
        }
        assert!((w.video_duration() - 20_000_000).abs() < 10_000);
        let bytes = w.finish().unwrap().into_inner();
        let find = |tag: &[u8]| bytes.windows(4).any(|w| w == tag);
        for tag in [
            &b"ftyp"[..],
            b"mdat",
            b"moov",
            b"avcC",
            b"esds",
            b"stss",
            b"co64",
        ] {
            assert!(find(tag), "{}", String::from_utf8_lossy(tag));
        }
        // The data's 64-bit size runs exactly to the index at the end.
        assert_eq!(bytes[36..44], [0, 0, 0, 1, b'm', b'd', b'a', b't']);
        let size = u64::from_be_bytes(bytes[44..52].try_into().unwrap()) as usize;
        let moov = &bytes[36 + size..];
        assert_eq!(&moov[4..8], b"moov");
        assert_eq!(
            u32::from_be_bytes(moov[..4].try_into().unwrap()) as usize,
            moov.len()
        );
    }

    /// The index a finished file ends with.
    fn index(file: &[u8]) -> &[u8] {
        let size = u64::from_be_bytes(file[44..52].try_into().unwrap());
        &file[36 + size as usize..]
    }

    /// Every box of this name in it, without its head.
    fn every<'a>(file: &'a [u8], name: &[u8; 4]) -> Vec<&'a [u8]> {
        let file = index(file);
        let found = file.windows(4).enumerate().filter(|(_, w)| *w == name);
        found.map(|(at, _)| inside(&file[at - 4..], name)).collect()
    }

    fn writer() -> Mp4Writer<Cursor<Vec<u8>>> {
        let video = params(Codec::H264, Colour::Sdr);
        Mp4Writer::new(Cursor::new(Vec::new()), video, &[SOUND]).unwrap()
    }

    /// A window made small gives no picture; the sound goes on.
    #[test]
    fn sound_that_no_picture_comes_for_goes_to_the_drive() {
        let mut w = writer();
        w.write_video(0, true, &frame(true)).unwrap();
        let mut most = 0;
        for i in 0..60 * 48_000 / 1024 {
            w.write_audio(0, i * 213_333, &[7; 300]).unwrap();
            most = most.max(w.audio[0].1.waits.len());
        }
        assert!(most <= 300 * 5 * 48_000 / 1024, "{most} bytes waited");
        w.write_video(600_000_000, true, &frame(true)).unwrap();
        // Cut off here, it has all of them but the last seconds'.
        let mut cut = Cursor::new(w.out.get_ref().clone());
        assert!(mend::mend(&mut cut).unwrap());
        let sizes = every(cut.get_ref(), b"stsz")[1];
        assert!(index::read(sizes, 8).unwrap() > 55 * 48_000 / 1024);
        let file = w.finish().unwrap().into_inner();
        // The first picture stays until the second.
        let times = every(&file, b"stts")[0];
        assert_eq!(index::read(times, 12).unwrap(), 60 * 90_000);
    }

    /// Its place is known only when the index of the unfinished file is
    /// written already.
    #[test]
    fn a_sound_that_begins_late_is_late_in_the_file() {
        let mut w = writer();
        for i in 0..300 {
            let key = i % 60 == 0;
            w.write_video(i * 166_667, key, &frame(key)).unwrap();
        }
        assert!(w.fragments > 0);
        for i in 0..100 {
            w.write_audio(0, 30_000_000 + i * 213_333, &[7; 9]).unwrap();
        }
        let file = w.finish().unwrap().into_inner();
        let edits = every(&file, b"elst")[0];
        let gap = index::read(edits, 8).unwrap();
        assert!((2_990..=3_010).contains(&gap), "{gap} ms");
    }

    /// Three times 2^32 parts of a second: forty hours of one picture.
    #[test]
    fn a_length_that_thirty_two_bits_do_not_hold_is_right() {
        let mut w = writer();
        let hour = 36_000_000_000;
        for i in 0..=40 {
            w.write_video(i * hour, true, &frame(true)).unwrap();
        }
        let file = w.finish().unwrap().into_inner();
        let video = every(&file, b"mdhd")[0];
        assert_eq!(index::scale(video), Some(VIDEO_SCALE as u32));
        let long = u64::from_be_bytes(video[24..32].try_into().unwrap());
        assert_eq!(long, 41 * 3600 * VIDEO_SCALE);
        // What follows the length is there too, and the file is read.
        assert_eq!(video.len(), 36);
        assert_eq!(video[32..34], 0x55C4u16.to_be_bytes());
        assert!(index_of(&mut Cursor::new(file)).unwrap().pieces.len() == 41);
    }

    proptest::proptest! {
        /// A file with wrong numbers in its index ends in an error or in a
        /// video, never in a crash: the whole program would go with it.
        #[test]
        fn a_damaged_index_is_no_crash(
            wrong in proptest::collection::vec(
                (0.0f64..1.0, proptest::sample::select(vec![0u8, 1, 0x7F, 0x80, 0xFF])), 1..12),
        ) {
            let mut w = writer();
            for i in 0..200 {
                let key = i % 60 == 0;
                w.write_video(i * 166_667, key, &frame(key)).unwrap();
                w.write_audio(0, i * 213_333, &[7; 9]).unwrap();
            }
            // What it has while it is recorded, and when it is whole.
            let open = w.out.get_ref().clone();
            let whole = w.finish().unwrap().into_inner();
            let from = whole.len() - index(&whole).len();
            for (mut file, from) in [(open, 0), (whole, from)] {
                for (at, byte) in &wrong {
                    let at = from + ((file.len() - from) as f64 * at) as usize;
                    file[at] = *byte;
                }
                let _ = index_of(&mut Cursor::new(file.clone()));
                let _ = crate::movie::Movie::open(Cursor::new(file.clone()));
                let _ = mend::mend(&mut Cursor::new(file));
            }
        }
    }

    #[test]
    fn a_sound_with_no_parts_in_a_second_is_damaged() {
        let mut w = writer();
        for i in 0..200 {
            let key = i % 60 == 0;
            w.write_video(i * 166_667, key, &frame(key)).unwrap();
            w.write_audio(0, i * 213_333, &[7; 9]).unwrap();
        }
        let open = w.out.get_ref().clone();
        let whole = w.finish().unwrap().into_inner();
        for mut file in [open, whole] {
            let sound = file.windows(4).enumerate().filter(|(_, w)| *w == b"mdhd");
            // The whole one's is in the index at its end.
            let at = sound.map(|(at, _)| at).next_back().unwrap();
            assert_eq!(file[at + 16..at + 20], 48_000u32.to_be_bytes());
            file[at + 16..at + 20].fill(0);
            assert!(
                !matches!(index_of(&mut Cursor::new(file.clone())), Ok(i) if !i.audio.is_empty())
            );
            let _ = mend::mend(&mut Cursor::new(file));
        }
    }

    #[test]
    fn a_marked_moment_begins_a_chapter() {
        let film = |marks: &[i64]| {
            let video = params(Codec::H264, Colour::Sdr);
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &[]).unwrap();
            for i in 0..180i64 {
                let key = i % 60 == 0;
                w.write_video(5_000_000 + i * 166_667, key, &frame(key))
                    .unwrap();
            }
            marks.iter().for_each(|m| w.mark(*m));
            w.finish().unwrap().into_inner()
        };
        assert!(every(&film(&[]), b"chpl").is_empty());
        let file = film(&[25_000_000, 15_000_000]);
        let mut right = vec![1, 0, 0, 0, 0, 0, 0, 0, 3];
        for (time, name) in [(0i64, b'1'), (10_000_000, b'2'), (20_000_000, b'3')] {
            right.extend_from_slice(&time.to_be_bytes());
            right.extend_from_slice(&[1, name]);
        }
        assert_eq!(every(&file, b"chpl"), [right]);
    }

    /// Windows' players take the last sound of a file, browsers the one that
    /// is on: both are to be the mix.
    #[test]
    fn three_sound_tracks_have_their_names_and_the_first_is_played() {
        let named = |name| AudioParams { name, ..SOUND };
        let sound = [named("Mix"), named("PC"), named("Microphone")];
        let video = params(Codec::H264, Colour::Sdr);
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &sound).unwrap();
        w.write_video(0, true, &frame(true)).unwrap();
        for i in 0..4 {
            for track in 0..3 {
                w.write_audio(track, i * 213_333, &[track as u8; 5])
                    .unwrap();
            }
            // There is no such track.
            w.write_audio(3, i * 213_333, &[9; 5]).unwrap();
        }
        let file = w.finish().unwrap().into_inner();
        let names: Vec<_> = every(&file, b"hdlr")[1..]
            .iter()
            .map(|h| String::from_utf8_lossy(&h[24..h.len() - 1]).into_owned())
            .collect();
        assert_eq!(names, ["PC", "Microphone", "Mix"]);
        let heads = every(&file, b"tkhd");
        let on: Vec<u8> = heads.iter().map(|h| h[3]).collect();
        assert_eq!(on, [7, 6, 6, 7]);
        // Which track, and how long: 3 frames of 1024 samples after the one
        // that leads in.
        assert!(heads[1..].iter().zip([3, 4, 2]).all(|(h, id)| h[15] == id));
        assert!(heads[1..].iter().all(|h| h[20..24] == 64u32.to_be_bytes()));
        // Each one's own bytes.
        for (i, track) in [1u8, 2, 0].iter().enumerate() {
            assert_eq!(data(&file, 1 + i)[..5], [*track; 5]);
        }
    }

    #[test]
    fn sound_says_how_far_from_the_first_picture_it_begins() {
        let list = |first: i64| {
            let video = params(Codec::H264, Colour::Sdr);
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &[SOUND]).unwrap();
            w.write_video(10_000_000, true, &frame(true)).unwrap();
            for i in 0..10 {
                w.write_audio(0, 10_000_000 + first + i * 213_333, &[1; 5])
                    .unwrap();
            }
            let file = w.finish().unwrap().into_inner();
            let count = every(&file, b"stsz")[1][11];
            let lists = every(&file, b"elst");
            let numbers = lists.first().map(|l| {
                let word = |c: &[u8]| i32::from_be_bytes(c.try_into().unwrap());
                l[8..].chunks(4).map(word).collect::<Vec<_>>()
            });
            (count, numbers.unwrap_or_default())
        };
        let one = 0x0001_0000;
        // The first frame's first half is never its own sound.
        assert_eq!(list(0), (10, vec![192, 1024, one]));
        // 5 ms later: nothing for 5 ms, then all of it.
        assert_eq!(list(50_000), (10, vec![5, -1, one, 192, 1024, one]));
        // 5 ms earlier: 240 samples more are not played.
        assert_eq!(list(-50_000), (10, vec![187, 1264, one]));
        // 15 ms earlier: the next frame is nearer, 6.3 ms after.
        assert_eq!(list(-150_000), (9, vec![6, -1, one, 170, 1024, one]));
    }

    #[test]
    fn the_sound_nearest_to_the_first_picture_may_have_come_before_it() {
        let video = params(Codec::H264, Colour::Sdr);
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &[SOUND]).unwrap();
        for i in 0..5 {
            w.write_audio(0, i * 213_333, &[i as u8; 5]).unwrap();
        }
        // 4 ms after the third of them: the encoder took its time.
        w.write_video(2 * 213_333 + 40_000, true, &frame(true))
            .unwrap();
        w.write_audio(0, 5 * 213_333, &[5; 5]).unwrap();
        let file = w.finish().unwrap().into_inner();
        assert_eq!(every(&file, b"stsz")[1][11], 4);
        assert_eq!(data(&file, 1)[..6], [2, 2, 2, 2, 2, 3]);
    }

    /// The boxes one after the other: name, where, how long.
    fn boxes(b: &[u8]) -> Vec<([u8; 4], usize, usize)> {
        let (mut out, mut at) = (Vec::new(), 0);
        while let Some(head) = b.get(at..at + 8) {
            let size = u32::from_be_bytes(head[..4].try_into().unwrap()) as usize;
            out.push((head[4..].try_into().unwrap(), at, size));
            at += size.max(8);
        }
        out
    }

    /// What is on the drive when the process is killed: whole fragments, the
    /// first with what a player must know, each saying where its own data is.
    #[test]
    fn a_file_that_was_never_finished_is_whole_up_to_its_last_fragment() {
        let video = params(Codec::H264, Colour::Sdr);
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &[SOUND]).unwrap();
        // 5 s at 60, a key frame every 2 s.
        let mut heard = 0;
        for i in 0..300i64 {
            let time = i * 166_667;
            w.write_video(time, i % 120 == 0, &frame(i % 120 == 0))
                .unwrap();
            while heard * 213_333 <= time {
                w.write_audio(0, heard * 213_333, &[heard as u8; 5])
                    .unwrap();
                heard += 1;
            }
        }
        let file = w.out.into_inner();
        let all = boxes(&file);
        let names: Vec<_> = all.iter().map(|(n, ..)| n).collect();
        assert_eq!(
            names,
            [b"ftyp", b"free", b"moov", b"moof", b"mdat", b"moof", b"mdat"]
        );
        let (_, last, long) = all[all.len() - 1];
        assert_eq!(last + long, file.len());
        let part = |i: usize| &file[all[i].1..all[i].1 + all[i].2];
        assert!(part(2).windows(4).any(|w| w == b"mvex"));
        let word = |b: &[u8]| u32::from_be_bytes(b[..4].try_into().unwrap());
        for (n, moof) in [part(3), part(5)].into_iter().enumerate() {
            let runs: Vec<&[u8]> = (0..moof.len() - 4)
                .filter(|i| &moof[*i..*i + 4] == b"trun")
                .map(|i| &moof[i + 4..])
                .collect();
            // 120 pictures of 16667 us, the first of which is a key frame.
            assert_eq!((word(&runs[0][4..]), runs.len()), (120, 2));
            assert_eq!(word(&runs[0][20..]), 0x0200_0000);
            assert_eq!(word(&runs[0][32..]), 0x0101_0000);
            let long: u32 = (0..120).map(|k| word(&runs[0][12 + 12 * k..])).sum();
            assert!(long.abs_diff(180_000) <= 1, "{long}");
            // Its own bytes are where it says.
            let whole = &file[all[3 + 2 * n].1..];
            let at = word(&runs[0][8..]) as usize;
            assert_eq!(whole[at..at + 5], [0, 0, 0, 3, 0x65]);
            let at = word(&runs[1][8..]) as usize;
            let first = if n == 0 { 0 } else { 93 };
            assert_eq!(
                whole[at..at + 6],
                [first, first, first, first, first, first + 1]
            );
        }
    }

    /// Killed at any moment: what was whole is a file like any other, the
    /// same as if it had ended there, and has nothing after its index.
    #[test]
    fn a_file_that_was_never_finished_is_mended() {
        let sound = [
            SOUND,
            AudioParams {
                name: "PC",
                ..SOUND
            },
        ];
        let write = |pictures: i64, finish: bool| {
            let video = params(Codec::H264, Colour::Hdr(LIGHT));
            let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &sound).unwrap();
            let mut heard = 0;
            for i in 0..pictures {
                let time = i * 166_667;
                w.write_video(time, i % 120 == 0, &frame(i % 120 == 0))
                    .unwrap();
                while heard * 213_333 <= time {
                    for track in 0..2 {
                        w.write_audio(track, 30_000 + heard * 213_333, &[track as u8; 5])
                            .unwrap();
                    }
                    heard += 1;
                }
            }
            if finish {
                w.finish().unwrap().into_inner()
            } else {
                w.out.into_inner()
            }
        };
        // The second fragment ends where the third begins, at 4 s.
        let mut cut = write(300, false);
        let all = cut.len();
        cut.extend_from_slice(&[0, 0, 1, 0, b'm', b'o', b'o', b'f', 1, 2, 3]);
        let mut file = Cursor::new(cut);
        assert!(mend(&mut file).unwrap());
        let mended = file.into_inner();
        assert!(mended.len() > all);
        assert_eq!(mended, write(240, true));
        // One that is finished, or no video at all, is left as it is.
        for other in [mended, vec![0; 100], write(60, false)] {
            let mut file = Cursor::new(other.clone());
            assert!(!mend(&mut file).unwrap());
            assert_eq!(file.into_inner(), other);
        }
    }

    #[test]
    fn nothing_written_is_an_error() {
        let w = Mp4Writer::new(
            Cursor::new(Vec::new()),
            params(Codec::H264, Colour::Sdr),
            &[],
        )
        .unwrap();
        assert!(w.finish().is_err());
    }
}
