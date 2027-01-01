//! What the encoders give, as files have it: H.264 and HEVC arrive as Annex-B
//! (start codes) and are stored length-prefixed, with the parameter sets kept
//! apart; AV1 arrives as OBUs and is stored so, but for the temporal
//! delimiters. Times are in 100 ns units, like Media Foundation's.

use crate::codec::Codec;
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};

/// Samples in one AAC-LC frame.
pub(crate) const AAC_FRAME: u32 = 1024;

/// How much later than its sound a picture may come from the encoder.
pub(crate) const LATER: i64 = 5 * 10_000_000;

/// The sound that came while there was no picture yet: its times, its data.
/// The first picture says how much of it is wanted.
#[derive(Default)]
pub(crate) struct Early(pub VecDeque<(i64, Vec<u8>)>);

impl Early {
    pub fn add(&mut self, time: i64, frame: &[u8]) {
        while self.0.front().is_some_and(|(t, _)| *t < time - LATER) {
            self.0.pop_front();
        }
        self.0.push_back((time, frame.to_vec()));
    }
}

/// The chapters of a video marked at these times (100 ns from its start):
/// when each begins, and its name, a number. Without a mark there are none.
pub(crate) fn chapters(marks: &[i64]) -> Vec<(i64, String)> {
    let mut times: Vec<i64> = marks.iter().copied().filter(|t| *t > 0).collect();
    if times.is_empty() {
        return Vec::new();
    }
    times.push(0);
    times.sort_unstable();
    times.dedup();
    // An MP4 counts them in one byte.
    times.truncate(255);
    let name = |(i, t)| (t, format!("{}", i + 1));
    times.into_iter().enumerate().map(name).collect()
}

/// What the sound tracks are called: the PC and the voice together, and each
/// on its own.
pub const SOUNDS: [&str; 3] = ["Mix", "PC", "Microphone"];

/// The NAL units in an Annex-B stream, without their start codes.
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push((i, i + 3));
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (n, &(_, body)) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(data.len(), |&(sc, _)| sc);
        // A 4-byte start code's leading zero (and any trailing zeros)
        // belong to no NAL unit.
        while end > body && data[end - 1] == 0 {
            end -= 1;
        }
        if end > body {
            out.push(&data[body..end]);
        }
    }
    out
}

/// A piece of an AV1 stream, its header included: what it is, and its bytes.
fn obus(data: &[u8]) -> Vec<(u8, &[u8])> {
    let mut out = Vec::new();
    let mut rest = data;
    while let Some(&head) = rest.first() {
        let extended = head & 4 != 0;
        let mut at = 1 + usize::from(extended);
        // One without its size runs to the end.
        let mut len = rest.len().saturating_sub(at);
        if head & 2 != 0 {
            let (mut size, mut shift) = (0usize, 0);
            while let Some(&b) = rest.get(at) {
                at += 1;
                size |= usize::from(b & 0x7F) << shift;
                shift += 7;
                if b & 0x80 == 0 || shift > 28 {
                    break;
                }
            }
            len = size;
        }
        let end = at.saturating_add(len);
        if end > rest.len() {
            break;
        }
        out.push(((head >> 3) & 0xF, &rest[..end]));
        rest = &rest[end..];
    }
    out
}

/// What is kept of a video's own description of itself: the parameter sets
/// (by their number), or AV1's sequence header.
#[derive(Default)]
pub(crate) struct Heads {
    first: Vec<(u8, Vec<u8>)>,
    /// Another encoder went on with it (a part that begins with pictures
    /// made again). A file has one description of its video, the first: from
    /// then on the pictures say theirs themselves.
    changed: bool,
}

impl Heads {
    /// `true`: the file does not say it yet, the picture must.
    fn keep(&mut self, kind: u8, bytes: &[u8]) -> bool {
        match self.first.iter().find(|(k, _)| *k == kind) {
            Some((_, old)) => self.changed |= old != bytes,
            None => self.first.push((kind, bytes.to_vec())),
        }
        self.changed
    }

    fn of(&self, kind: u8) -> &[u8] {
        self.first
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(&[], |(_, b)| b)
    }
}

/// The parts of a stream that describe it, by their numbers.
const H264_SETS: [u8; 2] = [7, 8];
const HEVC_SETS: [u8; 3] = [32, 33, 34];
const AV1_SEQUENCE: u8 = 1;
const AV1_DELIMITER: u8 = 2;

fn sets(codec: Codec) -> &'static [u8] {
    match codec {
        Codec::H264 => &H264_SETS,
        Codec::Hevc => &HEVC_SETS,
        Codec::Av1 => &[AV1_SEQUENCE],
    }
}

/// One encoded frame as the file has it; what describes the stream goes to
/// `heads`.
pub(crate) fn sample(codec: Codec, data: &[u8], heads: &mut Heads) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    if codec == Codec::Av1 {
        for (kind, obu) in obus(data) {
            if kind == AV1_SEQUENCE {
                heads.keep(kind, obu);
            }
            if kind != AV1_DELIMITER {
                out.extend_from_slice(obu);
            }
        }
        return out;
    }
    for nal in nal_units(data) {
        let (kind, delimiter) = match codec {
            Codec::Hevc => ((nal[0] >> 1) & 0x3F, 35),
            _ => (nal[0] & 0x1F, 9),
        };
        let wanted = !sets(codec).contains(&kind) || heads.keep(kind, nal);
        if wanted && kind != delimiter {
            out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            out.extend_from_slice(nal);
        }
    }
    out
}

/// Whether this is a picture that needs no other, by what it is made of;
/// `None` where it does not say. An encoder may call one so that a player
/// cannot begin with.
pub(crate) fn is_key(codec: Codec, data: &[u8]) -> Option<bool> {
    if codec == Codec::Av1 {
        // Each that one begins with has the sequence's header before it.
        let begins = |(kind, _): (u8, &[u8])| kind == AV1_SEQUENCE;
        return obus(data).into_iter().any(begins).then_some(true);
    }
    // The first slice says it: what is before it is short.
    let mut rest = data;
    while let Some(at) = rest.windows(3).position(|w| w == [0, 0, 1]) {
        rest = &rest[at + 3..];
        let head = *rest.first()?;
        let (kind, slices, keys) = match codec {
            Codec::Hevc => ((head >> 1) & 0x3F, 0..=31, 16..=21),
            _ => (head & 0x1F, 1..=5, 5..=5),
        };
        if slices.contains(&kind) {
            return Some(keys.contains(&kind));
        }
    }
    None
}

/// The light of the screen an HDR video was made on, which players use to
/// show it on another.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    /// Red, green, blue and white, as CIE x and y.
    pub primaries: [(f32, f32); 4],
    /// The darkest and the brightest it shows, nits.
    pub least: f32,
    pub most: f32,
    /// The brightest when all of it is.
    pub whole: f32,
}

impl Light {
    /// Nothing known of it.
    pub const NONE: Self = Self {
        primaries: [(0.0, 0.0); 4],
        least: 0.0,
        most: 0.0,
        whole: 0.0,
    };
}

/// What the numbers of the pictures mean.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Colour {
    /// BT.709, studio range.
    #[default]
    Sdr,
    /// BT.2020 with the PQ curve, ten bits, studio range (HDR10).
    Hdr(Light),
}

/// What the video track needs to know up front.
#[derive(Debug, Clone)]
pub struct VideoParams {
    pub width: u32,
    pub height: u32,
    pub codec: Codec,
    pub colour: Colour,
}

/// What a sound track needs to know up front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioParams {
    /// What players call it.
    pub name: &'static str,
    pub sample_rate: u32,
    pub channels: u16,
}

impl AudioParams {
    /// The AAC-LC AudioSpecificConfig for this rate and channel count.
    pub fn specific_config(&self) -> [u8; 2] {
        const RATES: [u32; 13] = [
            96_000, 88_200, 64_000, 48_000, 44_100, 32_000, 24_000, 22_050, 16_000, 12_000, 11_025,
            8_000, 7_350,
        ];
        let index = RATES
            .iter()
            .position(|&r| r == self.sample_rate)
            .unwrap_or(3) as u16;
        let object_type: u16 = 2; // AAC LC
        let bits = (object_type << 11) | (index << 7) | ((self.channels & 0xF) << 3);
        bits.to_be_bytes()
    }
}

pub(crate) fn bad(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, what)
}

/// A file that can be made shorter. Its `flush` waits until the drive has
/// all that was written: after a power cut there is nothing of what was
/// written after a flush without all that was before it.
pub trait Cut {
    fn cut(&mut self, long: u64) -> std::io::Result<()>;
}

#[cfg(test)]
impl Cut for std::io::Cursor<Vec<u8>> {
    fn cut(&mut self, long: u64) -> std::io::Result<()> {
        self.get_mut().truncate(long as usize);
        Ok(())
    }
}

/// Whether the drive has the picture or sound that ends at `end` and is
/// `long`. Windows makes a file longer first: what never came to the drive
/// before a power cut is zeros up to its end, and nothing here ends in so
/// many of its own.
pub(crate) fn came<F: Read + Seek>(file: &mut F, end: u64, long: u64) -> std::io::Result<bool> {
    let long = long.min(32);
    let mut last = Vec::new();
    file.seek(SeekFrom::Start(end - long))?;
    file.by_ref().take(long).read_to_end(&mut last)?;
    Ok(last.iter().any(|b| *b != 0))
}

/// What a decoder needs before the first frame, as `avcC`, `hvcC` or `av1C`
/// have it; `None` while the stream has not said it.
pub(crate) fn config(video: &VideoParams, heads: &Heads) -> Option<Vec<u8>> {
    let heads: Vec<&[u8]> = sets(video.codec).iter().map(|k| heads.of(*k)).collect();
    let deep = matches!(video.colour, Colour::Hdr(_));
    let mut b = Vec::new();
    match (video.codec, &heads[..]) {
        (Codec::H264, [sps, pps]) if sps.len() >= 4 && !pps.is_empty() => avcc(&mut b, sps, pps),
        (Codec::Hevc, [vps, sps, pps]) if !vps.is_empty() && !pps.is_empty() => {
            hvcc(&mut b, [vps, sps, pps], &profile_of(sps)?, deep);
        }
        (Codec::Av1, [sequence]) => {
            let level = level_of(sequence)?;
            b.push(0x81); // marker, version
            b.push(level.profile << 5 | level.level);
            // Tier, ten bits or eight, 4:2:0.
            b.push(u8::from(level.high) << 7 | u8::from(deep) << 6 | 0b1100);
            b.push(0);
            b.extend_from_slice(sequence);
        }
        _ => return None,
    }
    Some(b)
}

/// What [`config`] was made of, as an encoder gives it; empty for AV1, whose
/// key frames say it themselves. `None`: it is not one of ours.
pub(crate) fn sets_in(codec: Codec, config: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = match codec {
        Codec::H264 => 6,
        Codec::Hevc => 26,
        Codec::Av1 => return Some(out),
    };
    for _ in sets(codec) {
        let long = u16::from_be_bytes(*config.get(at..)?.first_chunk()?);
        let set = config.get(at + 2..)?.get(..long.into())?;
        out.extend_from_slice(&START);
        out.extend_from_slice(set);
        // How many of the next kind there are, and for HEVC its name, come
        // before it.
        at += 2 + usize::from(long) + if codec == Codec::Hevc { 3 } else { 1 };
    }
    Some(out)
}

/// What a NAL unit begins with in a stream.
const START: [u8; 4] = [0, 0, 0, 1];

/// A frame of a file as its encoder gave it, `sets` before it.
pub(crate) fn as_encoded(codec: Codec, sets: &[u8], sample: &[u8]) -> Vec<u8> {
    let mut out = sets.to_vec();
    if codec == Codec::Av1 {
        out.extend_from_slice(sample);
        return out;
    }
    let mut rest = sample;
    while let Some((long, after)) = rest.split_first_chunk::<4>() {
        let long = (u32::from_be_bytes(*long) as usize).min(after.len());
        let (nal, after) = after.split_at(long);
        out.extend_from_slice(&START);
        out.extend_from_slice(nal);
        rest = after;
    }
    out
}

fn avcc(b: &mut Vec<u8>, sps: &[u8], pps: &[u8]) {
    b.push(1);
    b.extend_from_slice(&sps[1..4]); // profile, compatibility, level
    b.push(0xFF); // 4-byte lengths
    b.push(0xE1); // one SPS
    b.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    b.extend_from_slice(sps);
    b.push(1);
    b.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    b.extend_from_slice(pps);
    if matches!(sps[1], 100 | 110 | 122 | 144) {
        // High profiles: 4:2:0, 8-bit, no SPS extensions.
        b.extend_from_slice(&[0xFD, 0xF8, 0xF8, 0x00]);
    }
}

/// Bits, the highest first.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn take(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let byte = self.data.get(self.at / 8)?;
            v = v << 1 | u32::from(byte >> (7 - self.at % 8) & 1);
            self.at += 1;
        }
        Some(v)
    }

    fn flag(&mut self) -> Option<bool> {
        self.take(1).map(|b| b == 1)
    }
}

/// The twelve bytes of an HEVC stream's profile and level, and whether its
/// layers are nested, from its sequence parameter set.
fn profile_of(sps: &[u8]) -> Option<([u8; 12], bool)> {
    // Without the bytes put in so that no start code appears by chance.
    let mut plain = Vec::with_capacity(16);
    for (i, &b) in sps.iter().enumerate() {
        let stuffed = b == 3 && i >= 2 && sps[i - 1] == 0 && sps[i - 2] == 0;
        if !stuffed {
            plain.push(b);
        }
        if plain.len() == 15 {
            break;
        }
    }
    // Two bytes of header, one of numbers, then the profile.
    let profile = plain.get(3..15)?.try_into().ok()?;
    Some((profile, plain[2] & 1 == 1))
}

fn hvcc(b: &mut Vec<u8>, sets: [&[u8]; 3], profile: &([u8; 12], bool), deep: bool) {
    let (profile, nested) = profile;
    let depth = if deep { 2 } else { 0 };
    b.push(1);
    b.extend_from_slice(profile);
    b.extend_from_slice(&[0xF0, 0x00]); // no least segmentation
    b.push(0xFC); // parallelism not said
    b.push(0xFD); // 4:2:0
    b.push(0xF8 | depth);
    b.push(0xF8 | depth);
    b.extend_from_slice(&[0, 0]); // average frame rate not said
    b.push(1 << 3 | u8::from(*nested) << 2 | 3); // one layer, 4-byte lengths
    b.push(sets.len() as u8);
    for (kind, set) in HEVC_SETS.iter().zip(sets) {
        b.push(0x80 | kind); // all of them are here
        b.extend_from_slice(&1u16.to_be_bytes());
        b.extend_from_slice(&(set.len() as u16).to_be_bytes());
        b.extend_from_slice(set);
    }
}

struct Av1Level {
    profile: u8,
    level: u8,
    high: bool,
}

/// What an AV1 sequence header says a decoder must be able to do.
fn level_of(sequence: &[u8]) -> Option<Av1Level> {
    // Past the header and the size.
    let head = *sequence.first()?;
    let mut at = 1 + usize::from(head & 4 != 0);
    if head & 2 != 0 {
        while sequence.get(at)? & 0x80 != 0 {
            at += 1;
        }
        at += 1;
    }
    let mut b = Bits {
        data: sequence.get(at..)?,
        at: 0,
    };
    let profile = b.take(3)? as u8;
    let _still = b.flag()?;
    if b.flag()? {
        // The short header of a still picture.
        return Some(Av1Level {
            profile,
            level: b.take(5)? as u8,
            high: false,
        });
    }
    if b.flag()? {
        // Timing: two numbers of 32 bits, and whether frames are even.
        b.take(32)?;
        b.take(32)?;
        if b.flag()? {
            let mut zeros = 0;
            while !b.flag()? {
                zeros += 1;
            }
            b.take(zeros)?;
        }
        if b.flag()? {
            // The decoder's model.
            b.take(5)?;
            b.take(32)?;
            b.take(10)?;
        }
    }
    let _delay = b.flag()?;
    b.take(5)?;
    b.take(12)?;
    let level = b.take(5)? as u8;
    Some(Av1Level {
        profile,
        level,
        high: level > 7 && b.flag()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nal_units_split_both_start_code_lengths() {
        let data = [
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4, 5,
        ];
        let nals = nal_units(&data);
        assert_eq!(nals, vec![&[0x67, 1, 2][..], &[0x68, 3], &[0x65, 4, 5]]);
    }

    #[test]
    fn a_key_frame_is_told_by_what_it_is_made_of() {
        let all = |parts: &[&[u8]]| -> Vec<u8> {
            let one = |p: &&[u8]| [&START[..], p].concat();
            parts.iter().flat_map(one).collect()
        };
        let sets: [&[u8]; 3] = [&[0x09, 0x10], &[0x67, 100, 0, 40], &[0x68, 0xEE]];
        let with = |slice: &'static [u8]| all(&[&sets[..], &[slice]].concat());
        let of = |data: &[u8]| is_key(Codec::H264, data);
        assert_eq!(of(&with(&[0x65, 1, 2])), Some(true));
        // Made of none before it, but what comes after it may be.
        assert_eq!(of(&with(&[0x41, 1, 2])), Some(false));
        assert_eq!(of(&all(&sets)), None);
        assert_eq!(of(&[]), None);
        let of = |kind: u8| is_key(Codec::Hevc, &all(&[&[0x40, 1, 9], &[kind << 1, 1, 7]]));
        assert_eq!(
            [0, 1, 19, 20, 21].map(of),
            [0, 0, 1, 1, 1].map(|k| Some(k == 1))
        );
        let of = |obus: &[u8]| is_key(Codec::Av1, obus);
        assert_eq!(of(&[0x12, 0, 0x0A, 1, 9, 0x32, 1, 7]), Some(true));
        assert_eq!(of(&[0x12, 0, 0x32, 1, 7]), None);
    }

    #[test]
    fn aac_config_for_48k_stereo() {
        let sound = AudioParams {
            name: "Mix",
            sample_rate: 48_000,
            channels: 2,
        };
        assert_eq!(sound.specific_config(), [0x11, 0x90]);
    }
}
