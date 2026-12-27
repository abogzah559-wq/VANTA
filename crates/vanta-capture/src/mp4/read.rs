//! The index of a finished MP4 of ours, read back ([`crate::movie`]).

use super::index::{boxes, find, read, scale};
use super::VIDEO_SCALE;
use crate::film::Form;
use crate::movie::{self, Index, Piece};
use crate::stream::{bad, Colour, Light, VideoParams, AAC_FRAME};
use std::io::{self, Read, Seek, SeekFrom};

/// More than the longest recording's index ever is.
const MOST: u64 = 512 << 20;

/// A second in the units of [`Piece::time`].
const SECOND: i64 = 10_000_000;

fn sixteen(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

fn long(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(*b.get(at..)?.first_chunk()?))
}

/// What the file says of itself and of its samples.
pub(crate) fn index_of<F: Read + Seek>(file: &mut F) -> io::Result<Index> {
    let moov = moov(file)?.ok_or_else(|| bad("the file has no index"))?;
    parse(&moov).ok_or_else(|| bad("the file's index is not one of ours"))
}

fn moov<F: Read + Seek>(file: &mut F) -> io::Result<Option<Vec<u8>>> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut at = 0;
    while at + 16 <= size {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut head)?;
        let short = read(&head, 0).unwrap_or_default();
        let (long, from) = match short {
            1 => (long(&head, 8).unwrap_or_default(), 16),
            n => (n.into(), 8),
        };
        if long < from || at.checked_add(long).is_none_or(|end| end > size) {
            return Ok(None);
        }
        // While it is recorded, what is after the index is its fragments.
        if &head[4..8] == b"moov" {
            if long > MOST || at + long != size {
                return Ok(None);
            }
            let mut own = Vec::new();
            file.seek(SeekFrom::Start(at + from))?;
            file.by_ref().take(long - from).read_to_end(&mut own)?;
            return Ok(Some(own));
        }
        at += long;
    }
    Ok(None)
}

fn parse(moov: &[u8]) -> Option<Index> {
    let mut video = None;
    let mut sounds = Vec::new();
    let mut pieces = Vec::new();
    for (name, trak) in boxes(moov) {
        if name != b"trak" {
            continue;
        }
        let id = read(find(trak, &[b"tkhd"])?, 12)?;
        let scale = scale(find(trak, &[b"mdia", b"mdhd"])?)?;
        let handler = find(trak, &[b"mdia", b"hdlr"])?;
        let table = find(trak, &[b"mdia", b"minf", b"stbl"])?;
        let entries = find(table, &[b"stsd"])?.get(8..)?;
        let (kind, own) = boxes(entries).into_iter().next()?;
        let track = id.checked_sub(1)? as usize;
        let from = pieces.len();
        samples(&mut pieces, track, table)?;
        let new = &mut pieces[from..];
        if handler.get(8..12)? == b"vide" {
            if u64::from(scale) != VIDEO_SCALE || track != 0 {
                return None;
            }
            // Up, so that the tick it is written in again is the same.
            new.iter_mut()
                .for_each(|p| p.time = units(p.time, scale, true));
            video = Some(picture(kind, own)?);
        } else {
            let name = handler.get(24..)?.split(|b| *b == 0).next()?;
            let name = std::str::from_utf8(name).ok()?;
            let after = after(trak, scale)?;
            new.iter_mut()
                .for_each(|p| p.time = units(after + p.time, scale, false));
            sounds.push((track, movie::sound(name, scale, sixteen(own, 16)?)));
        }
    }
    sounds.sort_by_key(|(track, _)| *track);
    // They are numbered one after the other; one without any sound is left
    // out of the file, and its number with it.
    for (i, (track, _)) in (1..).zip(&sounds) {
        let of = pieces.iter_mut().filter(|p| p.track == *track);
        of.for_each(|p| p.track = i);
    }
    let (video, config) = video?;
    Some(Index {
        form: Form::Mp4,
        video,
        config,
        audio: sounds.into_iter().map(|(_, sound)| sound).collect(),
        pieces,
        marks: find(moov, &[b"udta", b"chpl"]).map_or_else(Vec::new, chapters),
    })
}

/// The video's entry in the list of what samples are.
fn picture(kind: &[u8; 4], own: &[u8]) -> Option<(VideoParams, Vec<u8>)> {
    let codec = movie::codec(kind)?;
    let inner = boxes(own.get(78..)?);
    let of = |name: &[u8; 4]| inner.iter().find(|(n, _)| *n == name).map(|(_, own)| *own);
    let config = of(b"avcC").or(of(b"hvcC")).or(of(b"av1C"))?.to_vec();
    let curve = of(b"colr").and_then(|c| sixteen(c, 6));
    let colour = match curve {
        Some(16) => Colour::Hdr(light(of(b"mdcv"), of(b"clli")).unwrap_or(Light::NONE)),
        _ => Colour::Sdr,
    };
    let video = VideoParams {
        width: sixteen(own, 24)?.into(),
        height: sixteen(own, 26)?.into(),
        codec,
        colour,
    };
    Some((video, config))
}

fn light(mdcv: Option<&[u8]>, clli: Option<&[u8]>) -> Option<Light> {
    let (mdcv, clli) = (mdcv?, clli?);
    let place = |i: usize| {
        let one = |at| sixteen(mdcv, at).map(|v| f32::from(v) / 50_000.0);
        Some((one(i * 4)?, one(i * 4 + 2)?))
    };
    let nits = |at| read(mdcv, at).map(|v| v as f32 / 10_000.0);
    Some(Light {
        // Green is first there.
        primaries: [place(2)?, place(0)?, place(1)?, place(3)?],
        most: nits(16)?,
        least: nits(20)?,
        whole: sixteen(clli, 2)?.into(),
    })
}

/// So many parts of a second as 100 ns units; a time no video has (the file
/// is damaged) is the most there is.
fn units(parts: i64, scale: u32, up: bool) -> i64 {
    const FAR: i128 = 1 << 60;
    let scale = i128::from(scale);
    let more = if up { scale - 1 } else { 0 };
    let time = (i128::from(parts) * i128::from(SECOND) + more) / scale;
    time.clamp(-FAR, FAR) as i64
}

/// How many of its samples after the first picture a sound begins.
fn after(trak: &[u8], rate: u32) -> Option<i64> {
    let list = find(trak, &[b"edts", b"elst"])?;
    let lead = i64::from(AAC_FRAME);
    let from = read(list, 12)? as i32;
    Some(if from < 0 {
        i64::from(read(list, 8)?).checked_mul(rate.into())? / 1000
    } else {
        lead - i64::from(from)
    })
}

/// The samples of a track, their times in its own scale.
fn samples(out: &mut Vec<Piece>, track: usize, table: &[u8]) -> Option<()> {
    let list = |name: &[u8; 4], long: usize| -> Option<Vec<&[u8]>> {
        let own = find(table, &[name])?;
        let count = read(own, 4)? as usize;
        let own = own.get(8..)?.get(..count.checked_mul(long)?)?;
        Some(own.chunks_exact(long).collect())
    };
    let sizes = find(table, &[b"stsz"])?;
    let count = read(sizes, 8)? as usize;
    let sizes = sizes.get(12..)?.get(..count.checked_mul(4)?)?;
    let mut sizes = sizes.as_chunks::<4>().0.iter().map(|b| read(b, 0));
    let mut times = {
        let runs = list(b"stts", 8)?.into_iter();
        let runs = runs.filter_map(|r| Some((read(r, 0)?, read(r, 4)?)));
        let runs: Vec<_> = runs.collect();
        // More than this there is in none that is whole.
        let long = runs.iter().try_fold(0i64, |sum, (count, each)| {
            sum.checked_add(i64::from(*count).checked_mul(i64::from(*each))?)
        });
        long.filter(|long| *long < 1 << 60)?;
        let mut time = 0i64;
        runs.into_iter().flat_map(move |(count, each)| {
            let from = time;
            time += i64::from(count) * i64::from(each);
            (0..i64::from(count)).map(move |i| from + i * i64::from(each))
        })
    };
    // Without a list of key samples each of them is one.
    let keys: Option<Vec<u32>> =
        list(b"stss", 4).map(|l| l.into_iter().filter_map(|b| read(b, 0)).collect());
    let runs = list(b"stsc", 12)?;
    let mut n = 0;
    for (i, chunk) in (1..).zip(list(b"co64", 8)?) {
        let run = runs
            .iter()
            .rev()
            .find(|r| read(r, 0).is_some_and(|first| first <= i));
        let mut at = long(chunk, 0)?;
        for _ in 0..read(run?, 4)? {
            let size = sizes.next()??;
            n += 1;
            out.push(Piece {
                track,
                time: times.next()?,
                key: track == 0 && keys.as_ref().is_none_or(|k| k.binary_search(&n).is_ok()),
                at,
                size,
            });
            at = at.checked_add(size.into())?;
        }
    }
    Some(())
}

fn chapters(chpl: &[u8]) -> Vec<i64> {
    let count = chpl.get(8).copied().unwrap_or_default();
    let mut rest = chpl.get(9..).unwrap_or_default();
    let mut out = Vec::new();
    for _ in 0..count {
        let (Some(time), Some(name)) = (long(rest, 0), rest.get(8)) else {
            break;
        };
        out.push(time as i64);
        rest = rest.get(9 + usize::from(*name)..).unwrap_or_default();
    }
    out
}
