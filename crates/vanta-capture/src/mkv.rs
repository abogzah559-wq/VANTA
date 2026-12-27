//! The same videos as Matroska files (MKV): the pieces of the stream are
//! those of [`crate::mp4`], in clusters of about two seconds. A cluster is
//! whole by itself, so a recording that is cut off plays up to there; its
//! length and the list of its key frames come when it ends, or when it is
//! mended ([`mend`]).

use crate::codec::Codec;
use crate::stream::{self, bad, AudioParams, Colour, Cut, Early, Heads, VideoParams, AAC_FRAME};
use std::io::{self, Read, Seek, SeekFrom, Write};

mod read;

pub(crate) use read::index_of;

/// Times are in milliseconds.
const TICK: i64 = 10_000;

/// A cluster ends at the first key frame after this long, and at any frame
/// after so long, ms.
const CLUSTER: i64 = 1000;
const LONGEST: i64 = 2200;
/// Sound that no picture comes for (a window made small) waits so long at
/// most: a time in a cluster has sixteen bits, and what waits is lost with
/// the power.
const ALONE: i64 = 2 * LONGEST;

/// Where the length of the video and the list of what is where go, once
/// they are known.
const LIST_ROOM: usize = 112;
const LENGTH_ROOM: usize = 11;

const HEAD: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const LIST: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CLUSTER_ID: u32 = 0x1F43_B675;
const TIME: u32 = 0xE7;
const BLOCK: u32 = 0xA3;
const CUES: u32 = 0x1C53_BB6B;
const CHAPTERS: u32 = 0x1043_A770;

/// The segment's length while it is not known: to the end of the file,
/// however far that is.
const UNKNOWN: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

#[derive(Default)]
struct Sound {
    /// The time of its first frame, against the video's, and how many came.
    after: i64,
    frames: i64,
    early: Early,
}

/// Writes one MKV file.
pub struct MkvWriter<W: Write + Seek> {
    pub(crate) out: W,
    video: VideoParams,
    audio: Vec<(AudioParams, Sound)>,
    heads: Heads,
    /// The first picture's time (100 ns): the video's zero.
    start: Option<i64>,
    /// What waits for its cluster: track, time, key, data.
    waits: Vec<(u8, i64, bool, Vec<u8>)>,
    places: Places,
    pos: u64,
}

/// Where the parts of a file are, for its lists.
#[derive(Default)]
struct Places {
    /// The last picture's time and the one's before it, ms.
    last: [i64; 2],
    /// Where the segment's data begins, where each part of it does.
    segment: u64,
    info: u64,
    tracks: u64,
    length_at: u64,
    /// Key frames: when, and the place of the cluster that begins there.
    cues: Vec<(i64, u64)>,
    /// The marked moments, against the first picture's (100 ns).
    marks: Vec<i64>,
}

impl<W: Write + Seek> MkvWriter<W> {
    pub fn new(mut out: W, video: VideoParams, audio: &[AudioParams]) -> io::Result<Self> {
        let mut b = Vec::new();
        part(&mut b, HEAD, |b| {
            number(b, 0x4286, 1);
            number(b, 0x42F7, 1);
            number(b, 0x42F2, 4);
            number(b, 0x42F3, 8);
            text(b, 0x4282, "matroska");
            number(b, 0x4287, 4);
            number(b, 0x4285, 2);
        });
        id(&mut b, SEGMENT);
        b.extend_from_slice(&UNKNOWN);
        let segment = b.len() as u64;
        nothing(&mut b, LIST_ROOM);
        let info = b.len() as u64;
        part(&mut b, INFO, |b| {
            number(b, 0x2A_D7B1, TICK as u64 * 100);
            text(b, 0x4D80, "VANTA");
            text(b, 0x5741, "VANTA");
            nothing(b, LENGTH_ROOM);
        });
        let length_at = b.len() as u64 - LENGTH_ROOM as u64;
        out.write_all(&b)?;
        Ok(Self {
            out,
            video,
            audio: audio
                .iter()
                .map(|a| (a.clone(), Sound::default()))
                .collect(),
            heads: Heads::default(),
            start: None,
            waits: Vec::new(),
            places: Places {
                last: [0, -17],
                segment,
                info,
                length_at,
                ..Places::default()
            },
            pos: b.len() as u64,
        })
    }

    /// As [`crate::mp4::Mp4Writer::write_video`].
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
        let t = ((time - start).max(0) + TICK / 2) / TICK;
        let last = self.places.last[0];
        let t = if first { 0 } else { t.max(last + 1) };
        let long = self.waits.first().map_or(0, |w| t - w.1);
        if long >= LONGEST || key && long >= CLUSTER {
            self.cluster()?;
        }
        if !first {
            self.places.last = [t, last];
        }
        self.waits.push((1, t, key, sample));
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

    /// As [`crate::mp4::Mp4Writer::write_audio`].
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
        if frame.is_empty() || a.frames == 0 && after < -i64::from(AAC_FRAME / 2) {
            return Ok(());
        }
        if a.frames == 0 {
            a.after = after;
        }
        // Counted from the frame that leads in; players take that off.
        let samples = a.after + a.frames * i64::from(AAC_FRAME);
        a.frames += 1;
        let t = (samples * 1000 + rate / 2).div_euclid(rate).max(0);
        self.waits.push((2 + track as u8, t, true, frame.to_vec()));
        if self.waits.first().is_some_and(|w| t - w.1 >= ALONE) {
            self.cluster()?;
        }
        Ok(())
    }

    /// As [`crate::mp4::Mp4Writer::mark`].
    pub fn mark(&mut self, time: i64) {
        self.places
            .marks
            .extend(self.start.map(|start| time - start));
    }

    /// How long the video written so far runs, in 100 ns units.
    pub fn video_duration(&self) -> i64 {
        self.places.last[0] * TICK
    }

    /// Writes what waits as one cluster.
    fn cluster(&mut self) -> io::Result<()> {
        let mut b = Vec::new();
        if self.places.tracks == 0 {
            self.places.tracks = self.pos;
            let config = stream::config(&self.video, &self.heads)
                .ok_or_else(|| bad("the video does not say what it is"))?;
            self.tracks(&mut b, &config);
        }
        let mut waits = std::mem::take(&mut self.waits);
        waits.sort_by_key(|(track, t, ..)| (*t, *track));
        let from = waits.first().map_or(0, |w| w.1);
        let at = self.pos + b.len() as u64;
        if let Some((_, t, ..)) = waits.iter().find(|(track, _, key, _)| *track == 1 && *key) {
            self.places.cues.push((*t, at - self.places.segment));
        }
        part(&mut b, CLUSTER_ID, |b| {
            number(b, TIME, from as u64);
            for (track, t, key, data) in &waits {
                id(b, BLOCK);
                size(b, data.len() as u64 + 4);
                b.push(0x80 | track);
                b.extend_from_slice(&((t - from) as i16).to_be_bytes());
                b.push(if *key { 0x80 } else { 0 });
                b.extend_from_slice(data);
            }
        });
        self.out.write_all(&b)?;
        // Up to here it is safe.
        self.out.flush()?;
        self.pos += b.len() as u64;
        Ok(())
    }

    fn tracks(&self, b: &mut Vec<u8>, config: &[u8]) {
        part(b, TRACKS, |b| {
            part(b, 0xAE, |b| {
                number(b, 0xD7, 1);
                number(b, 0x73C5, 1);
                number(b, 0x83, 1); // video
                number(b, 0x9C, 0);
                let codec = match self.video.codec {
                    Codec::H264 => "V_MPEG4/ISO/AVC",
                    Codec::Hevc => "V_MPEGH/ISO/HEVC",
                    Codec::Av1 => "V_AV1",
                };
                text(b, 0x86, codec);
                bytes(b, 0x63A2, config);
                part(b, 0xE0, |b| {
                    number(b, 0xB0, self.video.width.into());
                    number(b, 0xBA, self.video.height.into());
                    colour(b, self.video.colour);
                });
            });
            for (i, (audio, _)) in self.audio.iter().enumerate() {
                part(b, 0xAE, |b| {
                    number(b, 0xD7, 2 + i as u64);
                    number(b, 0x73C5, 2 + i as u64);
                    number(b, 0x83, 2); // sound
                    number(b, 0x9C, 0);
                    // The first is the one to play.
                    number(b, 0x88, u64::from(i == 0));
                    text(b, 0x536E, audio.name);
                    text(b, 0x86, "A_AAC");
                    bytes(b, 0x63A2, &audio.specific_config());
                    let lead = u64::from(AAC_FRAME) * 1_000_000_000;
                    number(b, 0x56AA, lead / u64::from(audio.sample_rate));
                    part(b, 0xE1, |b| {
                        float(b, 0xB5, f64::from(audio.sample_rate));
                        number(b, 0x9F, audio.channels.into());
                    });
                });
            }
        });
    }

    /// Writes the lists and returns the output; an error as for an MP4.
    pub fn finish(mut self) -> io::Result<W> {
        if self.start.is_none() {
            return Err(bad("no video key frame was written"));
        }
        if !self.waits.is_empty() {
            self.cluster()?;
        }
        self.places.write(&mut self.out, self.pos)?;
        Ok(self.out)
    }
}

impl Places {
    /// Writes the lists of a file whose last cluster ends at `cues_at`.
    fn write<W: Write + Seek>(&self, out: &mut W, cues_at: u64) -> io::Result<()> {
        out.seek(SeekFrom::Start(cues_at))?;
        let mut b = Vec::new();
        let chapters = stream::chapters(&self.marks);
        if !chapters.is_empty() {
            part(&mut b, CHAPTERS, |b| {
                part(b, 0x45B9, |b| atoms(b, &chapters))
            });
        }
        let cues = cues_at + b.len() as u64;
        part(&mut b, CUES, |b| {
            for (t, place) in &self.cues {
                part(b, 0xBB, |b| {
                    number(b, 0xB3, *t as u64);
                    part(b, 0xB7, |b| {
                        number(b, 0xF7, 1);
                        number(b, 0xF1, *place);
                    });
                });
            }
        });
        out.write_all(&b)?;
        let end = cues_at + b.len() as u64;
        let mut list = Vec::new();
        part(&mut list, LIST, |b| {
            let places = [
                (INFO, self.info),
                (TRACKS, self.tracks),
                (CUES, cues),
                (CHAPTERS, cues_at),
            ];
            let n = if chapters.is_empty() { 3 } else { 4 };
            for (what, at) in &places[..n] {
                part(b, 0x4DBB, |b| {
                    bytes(b, 0x53AB, &what.to_be_bytes());
                    number(b, 0x53AC, at - self.segment);
                });
            }
        });
        let left = LIST_ROOM - list.len();
        nothing(&mut list, left);
        let mut length = Vec::new();
        float(
            &mut length,
            0x4489,
            (2 * self.last[0] - self.last[1]) as f64,
        );
        for (at, what) in [(self.segment, &list), (self.length_at, &length)] {
            out.seek(SeekFrom::Start(at))?;
            out.write_all(what)?;
        }
        // Last, once the rest is on the drive: with its length known, the
        // file is whole.
        out.flush()?;
        let long = (end - self.segment) | 0x0100_0000_0000_0000;
        out.seek(SeekFrom::Start(self.segment - 8))?;
        out.write_all(&long.to_be_bytes())?;
        out.flush()
    }
}

/// The elements from `at` to `end` in a file.
struct Parts<'f, F> {
    file: &'f mut F,
    at: u64,
    end: u64,
}

/// One of them: its name, where it begins, where its data does and how long
/// that is.
struct Part {
    id: u32,
    at: u64,
    data: u64,
    size: u64,
}

impl<F: Read + Seek> Parts<'_, F> {
    /// The next one, if all of it is there.
    fn next(&mut self) -> io::Result<Option<Part>> {
        let mut head = Vec::new();
        self.file.seek(SeekFrom::Start(self.at))?;
        let left = self.end.saturating_sub(self.at).min(12);
        self.file.by_ref().take(left).read_to_end(&mut head)?;
        let part = self.parse(&head);
        if let Some(part) = &part {
            self.at = part.data + part.size;
        }
        Ok(part)
    }

    fn parse(&self, head: &[u8]) -> Option<Part> {
        let names = head.first()?.leading_zeros() as usize + 1;
        let sizes = head.get(names)?.leading_zeros() as usize + 1;
        if names > 4 || sizes > 8 {
            return None;
        }
        let number = |b: &[u8]| b.iter().fold(0, |n, b| n << 8 | u64::from(*b));
        let id = number(&head[..names]) as u32;
        let size = number(head.get(names..names + sizes)?) & !(1 << (7 * sizes));
        let data = self.at + (names + sizes) as u64;
        let there = data + size <= self.end;
        there.then_some(Part {
            id,
            at: self.at,
            data,
            size,
        })
    }

    /// What `part` has in it.
    fn inside(&mut self, part: &Part) -> Parts<'_, F> {
        Parts {
            file: self.file,
            at: part.data,
            end: part.data + part.size,
        }
    }

    /// Whether all that is in `cluster` came to the drive.
    fn has(&mut self, cluster: &Part) -> io::Result<bool> {
        let mut own = self.inside(cluster);
        let mut last = None;
        while let Some(part) = own.next()? {
            last = Some((part.data + part.size, part.size));
        }
        match last {
            Some((end, long)) if own.at == own.end => stream::came(self.file, end, long),
            _ => Ok(false),
        }
    }

    /// The next picture of a cluster that begins at `from` ms: when it is,
    /// and whether it is a key frame.
    fn picture(&mut self, from: i64) -> io::Result<Option<(i64, bool)>> {
        while let Some(part) = self.next()? {
            let mut head = [0; 4];
            if part.id != BLOCK || part.size < 4 {
                continue;
            }
            self.file.seek(SeekFrom::Start(part.data))?;
            self.file.read_exact(&mut head)?;
            let [track, a, b, key] = head;
            if track == 0x81 {
                let t = from + i64::from(i16::from_be_bytes([a, b]));
                return Ok(Some((t, key & 0x80 != 0)));
            }
        }
        Ok(None)
    }

    /// The time a cluster begins at, ms: its first element.
    fn time(&mut self) -> io::Result<i64> {
        let part = self.next()?.filter(|p| p.id == TIME && p.size <= 8);
        let part = part.ok_or_else(|| bad("a cluster has no time"))?;
        let mut time = Vec::new();
        self.file.seek(SeekFrom::Start(part.data))?;
        self.file.by_ref().take(part.size).read_to_end(&mut time)?;
        Ok(time.iter().fold(0, |n, b| n << 8 | i64::from(*b)))
    }
}

/// Finishes a file that nobody ended, up to its last whole cluster; the
/// marks in it were not written yet. `false`: it has none. If the power goes
/// meanwhile, nobody ended it still.
pub fn mend<F: Read + Write + Seek + Cut>(file: &mut F) -> io::Result<bool> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut all = Parts {
        file,
        at: 0,
        end: size,
    };
    if all.next()?.is_none_or(|head| head.id != HEAD) {
        return Ok(false);
    }
    let segment = all.at;
    if all.next()?.is_some() {
        return Ok(true); // It says how long it is: it was ended.
    }
    all.at = segment + 4 + UNKNOWN.len() as u64;
    let mut places = Places {
        segment: all.at,
        ..Places::default()
    };
    let mut clusters = Vec::new();
    while let Some(part) = all.next()? {
        match part.id {
            INFO => {
                places.info = part.at;
                places.length_at = all.at - LENGTH_ROOM as u64;
            }
            TRACKS => places.tracks = part.at,
            CLUSTER_ID => clusters.push(part),
            LIST | 0xEC => {}
            _ => break,
        }
    }
    // Each was on the drive before the next: only the last may lack its data.
    if let Some(last) = clusters.last() {
        if !all.has(last)? {
            clusters.pop();
        }
    }
    let there = places.tracks > 0 && places.info > 0;
    let Some(last) = clusters.last().filter(|_| there) else {
        return Ok(false);
    };
    for part in &clusters {
        let mut own = all.inside(part);
        let from = own.time()?;
        // With a key frame, unless none came for long.
        if let Some((t, true)) = own.picture(from)? {
            places.cues.push((t, part.at - places.segment));
        }
    }
    let mut own = all.inside(last);
    let from = own.time()?;
    places.last = [from, from - 17];
    while let Some((t, _)) = own.picture(from)? {
        places.last = [t, places.last[0]];
    }
    let end = last.data + last.size;
    file.cut(end)?;
    places.write(file, end)?;
    Ok(true)
}

fn atoms(b: &mut Vec<u8>, chapters: &[(i64, String)]) {
    for (i, (time, name)) in (1..).zip(chapters) {
        part(b, 0xB6, |b| {
            number(b, 0x73C4, i);
            number(b, 0x91, *time as u64 * 100);
            part(b, 0x80, |b| {
                text(b, 0x85, name);
                text(b, 0x437C, "und");
            });
        });
    }
}

fn colour(b: &mut Vec<u8>, colour: Colour) {
    let (primaries, curve, matrix, bits) = match colour {
        Colour::Sdr => (1, 1, 1, 8),
        Colour::Hdr(_) => (9, 16, 9, 10),
    };
    part(b, 0x55B0, |b| {
        number(b, 0x55B1, matrix);
        number(b, 0x55B2, bits);
        number(b, 0x55B9, 1); // studio range
        number(b, 0x55BA, curve);
        number(b, 0x55BB, primaries);
        let Colour::Hdr(light) = colour else {
            return;
        };
        number(b, 0x55BC, light.most.round() as u64);
        number(b, 0x55BD, light.whole.round() as u64);
        part(b, 0x55D0, |b| {
            let places = light.primaries.iter().flat_map(|(x, y)| [*x, *y]);
            for (i, v) in places.chain([light.most, light.least]).enumerate() {
                float(b, 0x55D1 + i as u32, v.into());
            }
        });
    });
}

/// An element's name, as it is written.
fn id(b: &mut Vec<u8>, id: u32) {
    let skip = id.leading_zeros() as usize / 8;
    b.extend_from_slice(&id.to_be_bytes()[skip..]);
}

/// How long what follows is: as few bytes as hold it.
fn size(b: &mut Vec<u8>, long: u64) {
    // All ones is kept for "not known".
    let n = (1..8).find(|n| long < (1 << (7 * n)) - 1).unwrap_or(8);
    let marked = long | 1 << (7 * n);
    b.extend_from_slice(&marked.to_be_bytes()[8 - n..]);
}

fn part(b: &mut Vec<u8>, name: u32, body: impl FnOnce(&mut Vec<u8>)) {
    let mut inner = Vec::new();
    body(&mut inner);
    bytes(b, name, &inner);
}

fn bytes(b: &mut Vec<u8>, name: u32, data: &[u8]) {
    id(b, name);
    size(b, data.len() as u64);
    b.extend_from_slice(data);
}

fn text(b: &mut Vec<u8>, name: u32, text: &str) {
    bytes(b, name, text.as_bytes());
}

fn number(b: &mut Vec<u8>, name: u32, v: u64) {
    let skip = (v.leading_zeros() as usize / 8).min(7);
    bytes(b, name, &v.to_be_bytes()[skip..]);
}

fn float(b: &mut Vec<u8>, name: u32, v: f64) {
    bytes(b, name, &v.to_be_bytes());
}

/// Room for something later: `long` bytes that say nothing.
fn nothing(b: &mut Vec<u8>, long: usize) {
    b.push(0xEC);
    size(b, long as u64 - 2);
    b.resize(b.len() + long - 2, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const START: [u8; 21] = [
        0, 0, 0, 1, 0x67, 100, 0, 40, 0, 0, 0, 1, 0x68, 0xEE, 0, 0, 0, 1, 0x65, 1, 2,
    ];

    fn writer() -> MkvWriter<Cursor<Vec<u8>>> {
        let video = VideoParams {
            width: 1920,
            height: 1080,
            codec: Codec::H264,
            colour: Colour::Sdr,
        };
        let sound = |name| AudioParams {
            name,
            sample_rate: 48_000,
            channels: 2,
        };
        MkvWriter::new(Cursor::new(Vec::new()), video, &[sound("Mix"), sound("PC")]).unwrap()
    }

    /// 60 pictures a second with a key frame every two, and two sounds that
    /// begin 100 ms after them.
    fn feed(w: &mut MkvWriter<Cursor<Vec<u8>>>, secs: i64) {
        let mut sounds = 0;
        for i in 0..secs * 60 {
            let (time, key) = (5_000_000 + i * 166_667, i % 120 == 0);
            let data: &[u8] = if key {
                &START
            } else {
                &[0, 0, 0, 1, 0x41, 3, 4]
            };
            w.write_video(time, key, data).unwrap();
            while 1_000_000 + sounds * 213_333 <= i * 166_667 {
                for track in 0..2 {
                    let at = 6_000_000 + sounds * 213_333;
                    w.write_audio(track, at, &[0x21, 0x10]).unwrap();
                }
                sounds += 1;
            }
        }
    }

    /// A block: its track, when it is (ms) and whether it is a key frame.
    type Block = (u8, i64, bool);

    /// What a reader finds: the length it says it has, the clusters with
    /// their places, and the list of key frames.
    struct Found {
        long: f64,
        clusters: Vec<(u64, Vec<Block>)>,
        cues: Vec<(i64, u64)>,
    }

    fn all(file: &mut Cursor<Vec<u8>>, part: &Part) -> Vec<Part> {
        let mut parts = Parts {
            file,
            at: part.data,
            end: part.data + part.size,
        };
        let list = std::iter::from_fn(|| parts.next().unwrap()).collect();
        assert_eq!(parts.at, parts.end, "something is no element");
        list
    }

    fn data<'f>(file: &'f Cursor<Vec<u8>>, part: &Part) -> &'f [u8] {
        &file.get_ref()[part.data as usize..(part.data + part.size) as usize]
    }

    fn value(file: &Cursor<Vec<u8>>, parts: &[Part], id: u32) -> u64 {
        let part = parts.iter().find(|p| p.id == id).unwrap();
        data(file, part)
            .iter()
            .fold(0, |n, b| n << 8 | u64::from(*b))
    }

    /// Reads a file that is whole, every byte of it.
    fn read(file: Vec<u8>) -> Found {
        let end = file.len() as u64;
        let mut file = Cursor::new(file);
        let whole = Part {
            id: 0,
            at: 0,
            data: 0,
            size: end,
        };
        let top = all(&mut file, &whole);
        assert_eq!(
            top.iter().map(|p| p.id).collect::<Vec<_>>(),
            [HEAD, SEGMENT]
        );
        let segment = top[1].data;
        let parts = all(&mut file, &top[1]);
        // The list at the start says where the others are.
        assert_eq!(parts[0].id, LIST);
        for one in all(&mut file, &parts[0]) {
            let seek = all(&mut file, &one);
            let (what, at) = (value(&file, &seek, 0x53AB), value(&file, &seek, 0x53AC));
            let there = parts.iter().find(|p| p.at == segment + at);
            assert_eq!(there.map(|p| u64::from(p.id)), Some(what));
        }
        let of = |id| parts.iter().find(|p| p.id == id).unwrap();
        let info = all(&mut file, of(INFO));
        let long = f64::from_bits(value(&file, &info, 0x4489));
        assert_eq!(value(&file, &info, 0x2A_D7B1), 1_000_000);
        let mut found = Found {
            long,
            clusters: Vec::new(),
            cues: Vec::new(),
        };
        for part in parts.iter().filter(|p| p.id == CLUSTER_ID) {
            let own = all(&mut file, part);
            let from = value(&file, &own, TIME) as i64;
            let block = |p: &Part| {
                let b = data(&file, p);
                let t = from + i64::from(i16::from_be_bytes([b[1], b[2]]));
                (b[0] & 0x7F, t, b[3] == 0x80)
            };
            let blocks = own.iter().filter(|p| p.id == BLOCK).map(block).collect();
            found.clusters.push((part.at - segment, blocks));
        }
        for cue in all(&mut file, of(CUES)) {
            let own = all(&mut file, &cue);
            let time = value(&file, &own, 0xB3) as i64;
            let places = own.iter().find(|p| p.id == 0xB7).unwrap();
            let places = all(&mut file, places);
            found.cues.push((time, value(&file, &places, 0xF1)));
        }
        found
    }

    #[test]
    fn every_picture_and_sound_is_there_at_its_time() {
        let mut w = writer();
        feed(&mut w, 9);
        let found = read(w.finish().unwrap().into_inner());
        assert_eq!(found.clusters.len(), 5);
        let blocks: Vec<Block> = found.clusters.iter().flat_map(|(_, b)| b.clone()).collect();
        let times = |track: u8| {
            let of = blocks.iter().filter(move |(t, ..)| *t == track);
            of.map(|(_, t, _)| *t).collect::<Vec<_>>()
        };
        let pictures = times(1);
        assert_eq!(pictures.len(), 9 * 60);
        assert!((0..540).all(|i| (pictures[i as usize] - (i * 50 + 1) / 3).abs() <= 1));
        for track in [2, 3] {
            let sound = times(track);
            assert!(sound.len() > 410);
            let at = |i: usize| 100.0 + i as f64 * 64.0 / 3.0;
            assert!((0..sound.len()).all(|i| (sound[i] as f64 - at(i)).abs() <= 1.0));
        }
        assert!((found.long - 9000.0).abs() <= 2.0, "{}", found.long);
        // Every key frame is in the list, and begins its cluster.
        let keys: Vec<(i64, u64)> = found
            .clusters
            .iter()
            .map(|(place, blocks)| {
                let first = blocks.iter().find(|b| b.0 == 1).unwrap();
                assert!(first.2);
                (first.1, *place)
            })
            .collect();
        assert_eq!(found.cues, keys);
        assert!(blocks.iter().filter(|b| b.0 == 1 && b.2).count() == keys.len());
    }

    /// A window made small gives no picture; the sound goes on. A block's
    /// time has sixteen bits.
    #[test]
    fn sound_that_no_picture_comes_for_is_at_its_time_too() {
        let mut w = writer();
        w.write_video(0, true, &START).unwrap();
        let frames = 60 * 48_000 / 1024;
        for i in 0..frames {
            for track in 0..2 {
                w.write_audio(track, i * 213_333, &[0x21, 0x10]).unwrap();
            }
        }
        let there = w.pos;
        let file = w.finish().unwrap().into_inner();
        assert!(there * 100 > file.len() as u64 * 90, "it waits in memory");
        let found = read(file);
        let blocks = found.clusters.iter().flat_map(|(_, b)| b.clone());
        let sound: Vec<i64> = blocks.filter(|b| b.0 == 2).map(|b| b.1).collect();
        assert_eq!(sound.len() as i64, frames);
        let at = |i: usize| i as f64 * 64.0 / 3.0;
        assert!((0..sound.len()).all(|i| (sound[i] as f64 - at(i)).abs() <= 1.0));
    }

    #[test]
    fn a_marked_moment_begins_a_chapter() {
        let mut w = writer();
        feed(&mut w, 3);
        // Its first picture is at 0.5 s.
        w.mark(15_000_000);
        w.mark(25_000_000);
        w.mark(25_000_000);
        let file = w.finish().unwrap().into_inner();
        // The list at the start names it too.
        read(file.clone());
        let whole = Part {
            id: 0,
            at: 0,
            data: 0,
            size: file.len() as u64,
        };
        let mut file = Cursor::new(file);
        let segment = all(&mut file, &whole).pop().unwrap();
        let parts = all(&mut file, &segment);
        let own = parts.iter().find(|p| p.id == CHAPTERS).unwrap();
        let edition = all(&mut file, own).pop().unwrap();
        let mut found = Vec::new();
        for atom in all(&mut file, &edition) {
            let atom = all(&mut file, &atom);
            let shown = all(&mut file, atom.last().unwrap());
            let name = String::from_utf8(data(&file, &shown[0]).to_vec()).unwrap();
            found.push((value(&file, &atom, 0x91), name));
        }
        let s = 1_000_000_000;
        assert_eq!(
            found,
            [(0, "1".into()), (s, "2".into()), (2 * s, "3".into())]
        );
    }

    /// The encoder took its time over the first picture.
    #[test]
    fn the_sound_that_came_before_the_first_picture_is_there() {
        let mut w = writer();
        for i in 0..5 {
            for track in 0..2 {
                w.write_audio(track, i * 213_333, &[0x21, 0x10]).unwrap();
            }
        }
        // 4 ms after the third of them.
        w.write_video(2 * 213_333 + 40_000, true, &START).unwrap();
        let found = read(w.finish().unwrap().into_inner());
        let blocks = &found.clusters[0].1;
        let times = |n: u8| -> Vec<i64> {
            let own = blocks.iter().filter(|(track, ..)| *track == n);
            own.map(|(_, t, _)| *t).collect()
        };
        assert_eq!(times(2), [0, 17, 39]);
        assert_eq!(times(3), times(2));
    }

    /// Wherever the end is missing, what is before it is all there.
    #[test]
    fn a_file_cut_off_anywhere_is_finished_up_to_there() {
        let mut w = writer();
        feed(&mut w, 9);
        // As a crash leaves it: the last seconds never came to the drive.
        let cut = w.out.get_ref().clone();
        let whole = read(w.finish().unwrap().into_inner());
        let mut lengths = std::collections::BTreeSet::new();
        for long in (0..=cut.len()).step_by(97).chain([cut.len()]) {
            let mut file = Cursor::new(cut[..long].to_vec());
            if !mend(&mut file).unwrap() {
                lengths.insert(0);
                continue;
            }
            let file = file.into_inner();
            let found = read(file.clone());
            let n = found.clusters.len();
            lengths.insert(n);
            assert!(found.clusters[..] == whole.clusters[..n]);
            assert_eq!(found.cues, whole.cues[..n]);
            assert!((found.long - 2000.0 * n as f64).abs() <= 2.0);
            // Once is enough.
            let mut again = Cursor::new(file.clone());
            assert!(mend(&mut again).unwrap());
            assert!(again.into_inner() == file);
        }
        assert!(lengths.into_iter().eq(0..=4));
    }

    /// The power goes while the lists are written: the next start does it.
    #[test]
    fn mending_that_is_cut_off_is_done_again() {
        let mut w = writer();
        feed(&mut w, 9);
        let cut = w.out.get_ref().clone();
        let mut file = Cursor::new(cut.clone());
        assert!(mend(&mut file).unwrap());
        let whole = file.into_inner();
        // All was written but the length, which is last.
        let mut almost = whole.clone();
        let at = almost
            .windows(4)
            .position(|b| b == SEGMENT.to_be_bytes())
            .unwrap()
            + 4;
        almost[at..at + 8].copy_from_slice(&UNKNOWN);
        let mut file = Cursor::new(almost);
        assert!(mend(&mut file).unwrap());
        assert!(file.into_inner() == whole);
    }

    /// A long still picture: a cluster holds no more than its blocks' times
    /// can say.
    #[test]
    fn a_cluster_is_never_too_long_for_its_times() {
        let mut w = writer();
        w.write_video(0, true, &START).unwrap();
        for s in 1..60 {
            let still = &[0, 0, 0, 1, 0x41, 3, 4];
            w.write_video(s * 10_000_000, false, still).unwrap();
        }
        let found = read(w.finish().unwrap().into_inner());
        let of = found.clusters.iter().flat_map(|(_, b)| b).map(|b| b.1);
        assert!(of.eq((0..60).map(|s| s * 1000)));
        assert_eq!(found.cues, [(0, found.clusters[0].0)]);
    }
}
