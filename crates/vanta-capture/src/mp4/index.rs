//! The index of an MP4: what a player must know, as it is written when a
//! recording begins ([`open`]), and the same filled in with where every
//! sample is ([`close`]).

use super::{Table, VIDEO_SCALE};
use crate::codec::Codec;
use crate::stream::{self, AudioParams, Colour, VideoParams, AAC_FRAME};

/// What is in `moov` before the first fragment. `after`: how far from
/// the first picture each sound begins, in samples.
pub(super) fn open(video: &VideoParams, config: &[u8], audio: &[(&AudioParams, i64)]) -> Vec<u8> {
    let mut out = Vec::new();
    let b = &mut out;
    full(b, b"mvhd", 0, 0, |b| {
        b.extend_from_slice(&[0; 8]); // creation, modification
        word(b, 1000);
        word(b, 0);
        word(b, 0x0001_0000); // rate 1.0
        b.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
        b.extend_from_slice(&[0; 10]);
        matrix(b);
        b.extend_from_slice(&[0; 24]);
        word(b, audio.len() as u32 + 2);
    });
    video_trak(b, video, config);
    // The first is the one to play. Windows' players take the last of a
    // file whatever its marks say, others the one marked as on.
    let first = audio.iter().enumerate().take(1);
    for (i, (audio, after)) in audio.iter().enumerate().skip(1).chain(first) {
        audio_trak(b, i as u32, audio, *after);
    }
    boxed(b, b"mvex", |b| {
        for id in 1..=audio.len() as u32 + 1 {
            // Each fragment says all of it itself.
            full(b, b"trex", 0, 0, |b| {
                for v in [id, 1, 0, 0, 0] {
                    word(b, v);
                }
            });
        }
    });
    out
}

/// The boxes in `b`, one after the other: what each is called and has.
pub(super) fn boxes(mut b: &[u8]) -> Vec<(&[u8; 4], &[u8])> {
    let mut out = Vec::new();
    while let Some((size, rest)) = b.split_first_chunk::<4>() {
        let size = u32::from_be_bytes(*size) as usize;
        let (Some(own), Some(name)) = (b.get(8..size), rest.first_chunk::<4>()) else {
            break;
        };
        out.push((name, own));
        b = &b[size..];
    }
    out
}

/// The box at the end of `path` in `b`.
pub(super) fn find<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (name, rest) = path.split_first()?;
    let (_, own) = boxes(b).into_iter().find(|(n, _)| n == name)?;
    if rest.is_empty() {
        Some(own)
    } else {
        find(own, rest)
    }
}

pub(super) fn read(b: &[u8], at: usize) -> Option<u32> {
    let four = b.get(at..)?.first_chunk::<4>()?;
    Some(u32::from_be_bytes(*four))
}

/// How many parts a track's second has (`mdhd`); one that says none is
/// damaged.
pub(super) fn scale(mdhd: &[u8]) -> Option<u32> {
    let at = if mdhd.first() == Some(&1) { 20 } else { 12 };
    read(mdhd, at).filter(|scale| *scale > 0)
}

/// How long a track is: in its own time, and what is shown of it, ms.
fn long(trak: &[u8], t: &Table) -> Option<(u64, u64)> {
    let scale = u64::from(scale(find(trak, &[b"mdia", b"mdhd"])?)?);
    let whole = t.duration();
    let Some(list) = find(trak, &[b"edts", b"elst"]) else {
        return Some((whole, whole * 1000 / scale));
    };
    // What it begins with is nothing, or is left out.
    let last = list.len().checked_sub(12)?;
    let gap = if last > 8 { read(list, 8)? } else { 0 };
    let left_out = u64::from(read(list, last + 4)?);
    let shown = whole.saturating_sub(left_out) * 1000 / scale;
    Some((whole, u64::from(gap) + shown))
}

/// The index `open` made, for all the samples there are: `tables` has them
/// by the tracks' numbers. A track without any is left out. `marks`: the
/// moments chapters begin at. `None`: it is not one of ours.
pub(super) fn close(init: &[u8], tables: &[(u32, &Table)], marks: &[i64]) -> Option<Vec<u8>> {
    let mut traks = Vec::new();
    for (name, trak) in boxes(init) {
        if name == b"trak" {
            let id = read(find(trak, &[b"tkhd"])?, 12)?;
            let table = tables.iter().find(|(n, _)| *n == id);
            if let Some((_, t)) = table.filter(|(_, t)| !t.times.is_empty()) {
                traks.push((trak, *t, long(trak, t)?));
            }
        }
    }
    let movie = traks.iter().map(|(.., (_, ms))| *ms).max()?;
    let mut b = Vec::new();
    let mut good = Some(());
    boxed(&mut b, b"moov", |b| {
        for (name, own) in boxes(init) {
            match name {
                b"mvhd" => good = good.and(patched(b, name, own, 16, movie)),
                b"mvex" | b"trak" => {}
                _ => boxed(b, name, |b| b.extend_from_slice(own)),
            }
        }
        for (trak, t, long) in traks {
            boxed(b, b"trak", |b| good = good.and(fill(b, trak, t, long)));
        }
        let chapters = stream::chapters(marks);
        if !chapters.is_empty() {
            boxed(b, b"udta", |b| chpl(b, &chapters));
        }
    });
    good.map(|()| b)
}

/// The list of chapters as Nero wrote it, which players read.
fn chpl(b: &mut Vec<u8>, chapters: &[(i64, String)]) {
    full(b, b"chpl", 1, 0, |b| {
        word(b, 0);
        b.push(chapters.len() as u8);
        for (time, name) in chapters {
            b.extend_from_slice(&time.to_be_bytes());
            b.push(name.len() as u8);
            b.extend_from_slice(name.as_bytes());
        }
    });
}

/// The boxes in `own` with what is known of the track now. `None`: they
/// are damaged.
fn fill(b: &mut Vec<u8>, own: &[u8], t: &Table, long: (u64, u64)) -> Option<()> {
    let mut good = Some(());
    for (name, own) in boxes(own) {
        match name {
            b"tkhd" => patched(b, name, own, 20, long.1)?,
            b"mdhd" if long.0 >= u64::from(u32::MAX) => {
                // Thirteen hours of video: what the numbers of the first
                // version have no room for.
                let (scale, after) = (scale(own)?, own.get(20..)?);
                full(b, name, 1, 0, |b| {
                    b.extend_from_slice(&[0; 16]);
                    word(b, scale);
                    b.extend_from_slice(&long.0.to_be_bytes());
                    b.extend_from_slice(after);
                });
            }
            b"mdhd" => patched(b, name, own, 16, long.0)?,
            b"elst" => {
                let last = own.len().checked_sub(12)?;
                let gap = if last > 8 {
                    read(own, 8).unwrap_or(0)
                } else {
                    0
                };
                let shown = long.1.saturating_sub(gap.into());
                patched(b, name, own, last, shown)?;
            }
            b"stbl" => boxed(b, name, |b| {
                for (name, own) in boxes(own) {
                    match name {
                        b"stts" => stts(b, &t.durations()),
                        b"stss" => list(b, name, &t.keys),
                        b"stsc" => tables(b, t),
                        b"stsz" | b"co64" => {}
                        _ => boxed(b, name, |b| b.extend_from_slice(own)),
                    }
                }
            }),
            b"edts" | b"mdia" | b"minf" => {
                boxed(b, name, |b| good = good.and(fill(b, own, t, long)));
            }
            _ => boxed(b, name, |b| b.extend_from_slice(own)),
        }
    }
    good
}

/// A box again, with the number at `at` in it changed; `None`: it is too
/// short to have one there. A length there is no room for is not known.
fn patched(b: &mut Vec<u8>, name: &[u8; 4], own: &[u8], at: usize, v: u64) -> Option<()> {
    let mut own = own.to_vec();
    let v = u32::try_from(v).unwrap_or(u32::MAX);
    own.get_mut(at..at + 4)?.copy_from_slice(&v.to_be_bytes());
    boxed(b, name, |b| b.extend_from_slice(&own));
    Some(())
}

/// `stss`: the numbers of the key samples.
fn list(b: &mut Vec<u8>, name: &[u8; 4], numbers: &[u32]) {
    full(b, name, 0, 0, |b| {
        word(b, numbers.len() as u32);
        for n in numbers {
            word(b, *n);
        }
    });
}

fn video_trak(b: &mut Vec<u8>, video: &VideoParams, config: &[u8]) {
    let (w, h) = (video.width, video.height);
    let (entry, own) = match video.codec {
        Codec::H264 => (b"avc1", b"avcC"),
        Codec::Hevc => (b"hvc1", b"hvcC"),
        Codec::Av1 => (b"av01", b"av1C"),
    };
    boxed(b, b"trak", |b| {
        tkhd(b, 1, None, w, h);
        boxed(b, b"mdia", |b| {
            mdhd(b, VIDEO_SCALE as u32);
            hdlr(b, b"vide", "VideoHandler");
            boxed(b, b"minf", |b| {
                full(b, b"vmhd", 0, 1, |b| b.extend_from_slice(&[0; 8]));
                dinf(b);
                boxed(b, b"stbl", |b| {
                    full(b, b"stsd", 0, 0, |b| {
                        word(b, 1);
                        boxed(b, entry, |b| {
                            b.extend_from_slice(&[0; 6]);
                            b.extend_from_slice(&1u16.to_be_bytes());
                            b.extend_from_slice(&[0; 16]);
                            b.extend_from_slice(&(w as u16).to_be_bytes());
                            b.extend_from_slice(&(h as u16).to_be_bytes());
                            word(b, 0x0048_0000);
                            word(b, 0x0048_0000);
                            b.extend_from_slice(&[0; 4]);
                            b.extend_from_slice(&1u16.to_be_bytes());
                            b.extend_from_slice(&[0; 32]);
                            b.extend_from_slice(&0x0018u16.to_be_bytes());
                            b.extend_from_slice(&0xFFFFu16.to_be_bytes());
                            boxed(b, own, |b| b.extend_from_slice(config));
                            colour(b, video.colour);
                        });
                    });
                    stts(b, &[]);
                    list(b, b"stss", &[]);
                    tables(b, &Table::default());
                });
            });
        });
    });
}

/// The sound track number `n`, `after` samples from the start of the clip.
/// Players play the first and offer the others.
fn audio_trak(b: &mut Vec<u8>, n: u32, audio: &AudioParams, after: i64) {
    boxed(b, b"trak", |b| {
        tkhd(b, 2 + n, Some(n == 0), 0, 0);
        edits(b, after, after * 1000 / i64::from(audio.sample_rate));
        boxed(b, b"mdia", |b| {
            mdhd(b, audio.sample_rate);
            hdlr(b, b"soun", audio.name);
            boxed(b, b"minf", |b| {
                full(b, b"smhd", 0, 0, |b| b.extend_from_slice(&[0; 4]));
                dinf(b);
                boxed(b, b"stbl", |b| {
                    full(b, b"stsd", 0, 0, |b| {
                        b.extend_from_slice(&1u32.to_be_bytes());
                        boxed(b, b"mp4a", |b| {
                            b.extend_from_slice(&[0; 6]);
                            b.extend_from_slice(&1u16.to_be_bytes());
                            b.extend_from_slice(&[0; 8]);
                            b.extend_from_slice(&audio.channels.to_be_bytes());
                            b.extend_from_slice(&16u16.to_be_bytes());
                            b.extend_from_slice(&[0; 4]);
                            b.extend_from_slice(&(audio.sample_rate << 16).to_be_bytes());
                            full(b, b"esds", 0, 0, |b| esds(b, audio));
                        });
                    });
                    stts(b, &[]);
                    tables(b, &Table::default());
                });
            });
        });
    });
}

/// Where a sound track lies in the clip: `samples` after its start (`after`
/// in ms), or with that much of it left out before.
///
/// A sound begins one frame before its own: the first that comes out of a
/// decoder is half of what came before it. Players that read this list leave
/// it out; Windows' own decoder keeps it to itself, and reads no list.
/// Zero long: to the end of what is written, however far that is.
fn edits(b: &mut Vec<u8>, samples: i64, after: i64) {
    let own = AAC_FRAME as i32;
    let mut list: Vec<(u32, i32)> = Vec::new();
    if samples > 0 {
        // Nothing, and then all of it.
        list.push((after as u32, -1));
        list.push((0, own));
    } else {
        list.push((0, own - samples as i32));
    }
    boxed(b, b"edts", |b| {
        full(b, b"elst", 0, 0, |b| {
            b.extend_from_slice(&(list.len() as u32).to_be_bytes());
            for (long, from) in list {
                b.extend_from_slice(&long.to_be_bytes());
                b.extend_from_slice(&from.to_be_bytes());
                b.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // at its own speed
            }
        });
    });
}

pub(super) fn word(b: &mut Vec<u8>, v: u32) {
    b.extend_from_slice(&v.to_be_bytes());
}

/// Writes a box: size, type, then what `body` adds.
pub(super) fn boxed(out: &mut Vec<u8>, kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(kind);
    body(out);
    let size = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&size.to_be_bytes());
}

/// A box with a version and flags.
pub(super) fn full(
    out: &mut Vec<u8>,
    kind: &[u8; 4],
    version: u8,
    flags: u32,
    body: impl FnOnce(&mut Vec<u8>),
) {
    boxed(out, kind, |b| {
        b.push(version);
        b.extend_from_slice(&flags.to_be_bytes()[1..]);
        body(b);
    });
}

fn matrix(b: &mut Vec<u8>) {
    for v in [0x0001_0000u32, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        b.extend_from_slice(&v.to_be_bytes());
    }
}

/// `sound`: a sound track, and whether it is the one that is played.
fn tkhd(b: &mut Vec<u8>, id: u32, sound: Option<bool>, w: u32, h: u32) {
    // In the movie, in the preview; enabled.
    let flags = if sound == Some(false) { 6 } else { 7 };
    full(b, b"tkhd", 0, flags, |b| {
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&id.to_be_bytes());
        b.extend_from_slice(&[0; 4]);
        word(b, 0);
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&[0; 2]); // layer
                                      // One of the sound tracks at a time.
        b.extend_from_slice(&u16::from(sound.is_some()).to_be_bytes());
        b.extend_from_slice(&(u16::from(sound.is_some()) << 8).to_be_bytes()); // volume
        b.extend_from_slice(&[0; 2]);
        matrix(b);
        b.extend_from_slice(&(w << 16).to_be_bytes());
        b.extend_from_slice(&(h << 16).to_be_bytes());
    });
}

fn mdhd(b: &mut Vec<u8>, scale: u32) {
    full(b, b"mdhd", 0, 0, |b| {
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&scale.to_be_bytes());
        word(b, 0);
        b.extend_from_slice(&0x55C4u16.to_be_bytes()); // language "und"
        b.extend_from_slice(&[0; 2]);
    });
}

fn hdlr(b: &mut Vec<u8>, kind: &[u8; 4], name: &str) {
    full(b, b"hdlr", 0, 0, |b| {
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(kind);
        b.extend_from_slice(&[0; 12]);
        b.extend_from_slice(name.as_bytes());
        b.push(0);
    });
}

fn dinf(b: &mut Vec<u8>) {
    boxed(b, b"dinf", |b| {
        full(b, b"dref", 0, 0, |b| {
            b.extend_from_slice(&1u32.to_be_bytes());
            // The data is in this file.
            full(b, b"url ", 0, 1, |_| {});
        });
    });
}

fn stts(b: &mut Vec<u8>, runs: &[(u32, u32)]) {
    full(b, b"stts", 0, 0, |b| {
        b.extend_from_slice(&(runs.len() as u32).to_be_bytes());
        for (count, dur) in runs {
            b.extend_from_slice(&count.to_be_bytes());
            b.extend_from_slice(&dur.to_be_bytes());
        }
    });
}

/// `stsc`, `stsz` and `co64`: each fragment's samples are a chunk.
fn tables(b: &mut Vec<u8>, t: &Table) {
    // From which chunk on there are how many samples in each.
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for (i, (_, count)) in t.chunks.iter().enumerate() {
        if runs.last().is_none_or(|(_, c)| c != count) {
            runs.push((i as u32 + 1, *count));
        }
    }
    full(b, b"stsc", 0, 0, |b| {
        word(b, runs.len() as u32);
        for (first, count) in runs {
            for v in [first, count, 1] {
                word(b, v);
            }
        }
    });
    full(b, b"stsz", 0, 0, |b| {
        b.extend_from_slice(&0u32.to_be_bytes());
        b.extend_from_slice(&(t.sizes.len() as u32).to_be_bytes());
        for s in &t.sizes {
            b.extend_from_slice(&s.to_be_bytes());
        }
    });
    full(b, b"co64", 0, 0, |b| {
        word(b, t.chunks.len() as u32);
        for (at, _) in &t.chunks {
            b.extend_from_slice(&at.to_be_bytes());
        }
    });
}

/// What the colours mean: `colr`, and for HDR the screen's light (`mdcv`,
/// `clli`).
fn colour(b: &mut Vec<u8>, colour: Colour) {
    let (primaries, curve, matrix) = match colour {
        Colour::Sdr => (1u16, 1u16, 1u16),
        Colour::Hdr(_) => (9, 16, 9),
    };
    boxed(b, b"colr", |b| {
        b.extend_from_slice(b"nclx");
        for v in [primaries, curve, matrix] {
            b.extend_from_slice(&v.to_be_bytes());
        }
        b.push(0); // studio range
    });
    let Colour::Hdr(light) = colour else {
        return;
    };
    let [r, g, blue, white] = light.primaries;
    boxed(b, b"mdcv", |b| {
        // Green first, in steps of 0.00002; light in steps of 0.0001 nits.
        for (x, y) in [g, blue, r, white] {
            for v in [x, y] {
                b.extend_from_slice(&((v * 50_000.0).round() as u16).to_be_bytes());
            }
        }
        for v in [light.most, light.least] {
            b.extend_from_slice(&((v * 10_000.0).round() as u32).to_be_bytes());
        }
    });
    boxed(b, b"clli", |b| {
        for v in [light.most, light.whole] {
            b.extend_from_slice(&(v.round() as u16).to_be_bytes());
        }
    });
}

fn esds(b: &mut Vec<u8>, audio: &AudioParams) {
    let asc = audio.specific_config();
    // ES descriptor > decoder config (> specific info) + SL config.
    let dsi = descriptor(0x05, &asc);
    let mut dcd = vec![0x40, 0x15, 0, 0, 0];
    dcd.extend_from_slice(&0u32.to_be_bytes()); // max bitrate
    dcd.extend_from_slice(&0u32.to_be_bytes()); // average bitrate
    dcd.extend_from_slice(&dsi);
    let dcd = descriptor(0x04, &dcd);
    let sl = descriptor(0x06, &[0x02]);
    let mut es = vec![0, 2, 0]; // ES id 2, no flags
    es.extend_from_slice(&dcd);
    es.extend_from_slice(&sl);
    b.extend_from_slice(&descriptor(0x03, &es));
}

fn descriptor(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut d = vec![tag];
    let len = body.len() as u32;
    // Four-byte length, the common form.
    d.extend_from_slice(&[
        0x80 | ((len >> 21) & 0x7F) as u8,
        0x80 | ((len >> 14) & 0x7F) as u8,
        0x80 | ((len >> 7) & 0x7F) as u8,
        (len & 0x7F) as u8,
    ]);
    d.extend_from_slice(body);
    d
}
