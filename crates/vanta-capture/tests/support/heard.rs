//! What is in a video file, as Windows' own player has it: when a sound
//! made for the tests is heard, and when a picture turns light.

use std::path::Path;
use std::sync::LazyLock;
use windows::Win32::Media::MediaFoundation::*;

pub const RATE: u32 = 48_000;

/// Samples in a mark.
pub const MARK: usize = 960;

/// A mark: a short beep that is told from anything else.
pub fn mark(i: usize) -> f32 {
    let (p, w) = (i as f32 / MARK as f32, i as f32 / RATE as f32);
    (w * 2000.0 * std::f32::consts::TAU).sin() * (p * std::f32::consts::PI).sin()
}

/// A mark, and the same a quarter of a wave on.
static BOTH: LazyLock<Vec<[f64; 2]>> = LazyLock::new(|| {
    let one = |i: usize| {
        let p = i as f64 / MARK as f64 * std::f64::consts::PI;
        let w = i as f64 / f64::from(RATE) * 2000.0 * std::f64::consts::TAU;
        [p.sin() * w.sin(), p.sin() * w.cos()]
    };
    (0..MARK).map(one).collect()
});

/// How much of a mark is in `sound` from its first sample on.
fn like(sound: &[f32]) -> f64 {
    // Both halves of the wave: whatever turned it on the way.
    let (mut a, mut b) = (0.0f64, 0.0f64);
    for (s, both) in sound[..MARK].iter().zip(&*BOTH) {
        a += f64::from(*s) * both[0];
        b += f64::from(*s) * both[1];
    }
    (a * a + b * b).sqrt()
}

/// Where a mark begins that is at the same place in each of `pieces`, in
/// samples, however little of it is heard; and how many times clearer it is
/// than what else is in them.
#[allow(dead_code)] // as below
pub fn together(pieces: &[&[f32]]) -> (usize, f64) {
    const STEP: usize = 12;
    let long = pieces.iter().map(|p| p.len()).min().unwrap_or(0);
    let places = (0..long.saturating_sub(MARK)).step_by(STEP);
    // One loud noise is not to outweigh the others.
    let all: Vec<Vec<f64>> = pieces
        .iter()
        .map(|p| {
            let one: Vec<f64> = places.clone().map(|at| like(&p[at..])).collect();
            let sum = one.iter().sum::<f64>().max(1e-12);
            one.into_iter().map(|v| v / sum).collect()
        })
        .collect();
    let sums = (0..places.len()).map(|k| all.iter().map(|one| one[k]).sum::<f64>());
    let sums: Vec<f64> = sums.collect();
    let Some(best) = (0..sums.len()).max_by(|a, b| sums[*a].total_cmp(&sums[*b])) else {
        return (0, 0.0);
    };
    let mut sorted = sums.clone();
    sorted.sort_by(f64::total_cmp);
    (
        best * STEP,
        sums[best] / sorted[sorted.len() / 2].max(1e-12),
    )
}

/// Where the marks in `sound` begin, in samples: what is at least half as
/// clear as the clearest.
pub fn marks(sound: &[f32]) -> Vec<usize> {
    const STEP: usize = 48;
    let ends = sound.len().saturating_sub(MARK);
    let rough: Vec<f64> = (0..ends)
        .step_by(STEP)
        .map(|at| like(&sound[at..]))
        .collect();
    let most = rough.iter().copied().fold(0.0, f64::max);
    let mut found = Vec::new();
    let mut i = 0;
    while i < rough.len() {
        if rough[i] < most / 2.0 {
            i += 1;
            continue;
        }
        // The best of this hill, to the sample.
        let hill = rough[i..].iter().take_while(|v| **v >= most / 2.0).count();
        let around = i * STEP..((i + hill) * STEP).min(ends);
        found.extend(around.max_by(|x, y| like(&sound[*x..]).total_cmp(&like(&sound[*y..]))));
        i += hill;
    }
    found
}

/// Reads one stream of a file, piece by piece: the time (seconds) and the
/// bytes of each.
fn read(
    path: &Path,
    major: &windows::core::GUID,
    sub: &windows::core::GUID,
    nth: usize,
    mut piece: impl FnMut(f64, &[u8]),
) {
    // SAFETY: Media Foundation objects made and used here; the buffers are
    // read while they are locked.
    unsafe {
        let url = windows::core::HSTRING::from(path.as_os_str());
        let mut wishes = None;
        MFCreateAttributes(&mut wishes, 1).unwrap();
        let wishes = wishes.unwrap();
        wishes
            .SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            .unwrap();
        let reader = MFCreateSourceReaderFromURL(&url, &wishes).unwrap();
        let there = |i: &u32| reader.GetNativeMediaType(*i, 0).is_ok();
        let right = |i: &u32| {
            let kind = reader.GetNativeMediaType(*i, 0).unwrap();
            kind.GetGUID(&MF_MT_MAJOR_TYPE).unwrap() == *major
        };
        let streams: Vec<u32> = (0..).take_while(there).filter(right).collect();
        // Windows has an MP4's the other way round: the first sound track,
        // which is the last in the file, then the others from the last on.
        let mkv = path.extension().is_some_and(|e| e == "mkv");
        let nth = if mkv { nth } else { streams.len() - nth };
        let stream = streams[nth % streams.len()];
        let all = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
        reader.SetStreamSelection(all, false).unwrap();
        reader.SetStreamSelection(stream, true).unwrap();
        let kind = MFCreateMediaType().unwrap();
        kind.SetGUID(&MF_MT_MAJOR_TYPE, major).unwrap();
        kind.SetGUID(&MF_MT_SUBTYPE, sub).unwrap();
        reader.SetCurrentMediaType(stream, None, &kind).unwrap();
        loop {
            let (mut flags, mut time, mut sample) = (0, 0, None);
            let (f, t, s) = (
                Some(&raw mut flags),
                Some(&raw mut time),
                Some(&raw mut sample),
            );
            reader.ReadSample(stream, 0, None, f, t, s).unwrap();
            if let Some(sample) = sample.take() {
                let buffer = sample.ConvertToContiguousBuffer().unwrap();
                let (mut at, mut len) = (std::ptr::null_mut(), 0);
                buffer.Lock(&mut at, None, Some(&mut len)).unwrap();
                piece(
                    time as f64 / 1e7,
                    std::slice::from_raw_parts(at, len as usize),
                );
                buffer.Unlock().unwrap();
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return;
            }
        }
    }
}

/// The sound track number `track` of a file, mono, and the time of its first
/// sample, seconds.
pub fn heard(path: &Path, track: usize) -> (Vec<f32>, f64) {
    let (mut out, mut from) = (Vec::new(), None);
    read(
        path,
        &MFMediaType_Audio,
        &MFAudioFormat_Float,
        track,
        |time, bytes| {
            from.get_or_insert(time);
            let float = |b: &[u8; 4]| f32::from_le_bytes(*b);
            let samples = bytes.as_chunks::<8>().0;
            out.extend(samples.iter().map(|s| {
                let both = s.as_chunks::<4>().0;
                (float(&both[0]) + float(&both[1])) / 2.0
            }));
        },
    );
    (out, from.unwrap_or(0.0))
}

/// `long` samples of the sound track number `track` from each of the times
/// `at` on (seconds, in order), of a file too long to be read whole.
#[allow(dead_code)] // as below
pub fn pieces(path: &Path, track: usize, at: &[f64], long: usize) -> Vec<Vec<f32>> {
    let from = begins(path, track);
    let first = |t: &f64| ((t - from) * f64::from(RATE)).round().max(0.0) as usize;
    let first: Vec<usize> = at.iter().map(first).collect();
    let mut out = vec![Vec::with_capacity(long); at.len()];
    let (mut next, mut done) = (0, 0);
    read(
        path,
        &MFMediaType_Audio,
        &MFAudioFormat_Float,
        track,
        |_, bytes| {
            for s in bytes.as_chunks::<8>().0 {
                while done < first.len() && next >= first[done] + long {
                    done += 1;
                }
                for (from, piece) in first[done..].iter().zip(&mut out[done..]) {
                    if next < *from {
                        break;
                    }
                    let both = s.as_chunks::<4>().0;
                    piece.push((f32::from_le_bytes(both[0]) + f32::from_le_bytes(both[1])) / 2.0);
                }
                next += 1;
            }
        },
    );
    out
}

/// Where the first sample of [`heard`] belongs, seconds, by the list that
/// Windows' player does not read and others do.
#[allow(dead_code)] // as below
pub fn begins(path: &Path, track: usize) -> f64 {
    let file = std::fs::read(path).unwrap();
    // The lists are after the pictures and the sound: only there.
    let moov = file.windows(4).rposition(|w| w == b"moov").unwrap();
    let lists = file[moov..]
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == b"elst");
    let lists: Vec<usize> = lists.map(|(i, _)| moov + i + 12).collect();
    // The first track is the last in the file.
    let at = lists[(track + lists.len() - 1) % lists.len()];
    let word = |i: usize| i32::from_be_bytes(file[at + i * 4..at + i * 4 + 4].try_into().unwrap());
    match (word(0), word(1)) {
        // Nothing for so long, ms.
        (after, -1) => f64::from(after) / 1e3,
        // The first 1024 samples stay in Windows' decoder.
        (_, left_out) => -f64::from(left_out - 1024) / f64::from(RATE),
    }
}

/// When the middle of a file's picture turns from dark to light, seconds.
#[allow(dead_code)] // not every test of these has pictures
pub fn flashes(path: &Path) -> Vec<f64> {
    let (mut all, mut light) = (Vec::new(), true);
    read(
        path,
        &MFMediaType_Video,
        &MFVideoFormat_RGB32,
        0,
        |time, bytes| {
            let now = bytes[bytes.len() / 8 * 4 + 1] > 128;
            if now && !light {
                all.push(time);
            }
            light = now;
        },
    );
    all
}
