//! The lists of a finished MKV of ours, read back ([`crate::movie`]).

use super::{Part, Parts, BLOCK, CHAPTERS, CLUSTER_ID, HEAD, SEGMENT, TICK, TRACKS};
use crate::film::Form;
use crate::movie::{self, Index, Piece};
use crate::stream::{bad, AudioParams, Colour, Light, VideoParams};
use std::io::{self, Cursor, Read, Seek, SeekFrom};

/// More than its lists ever are.
const MOST: u64 = 64 << 20;

/// What the file says of itself and of its samples.
pub(crate) fn index_of<F: Read + Seek>(file: &mut F) -> io::Result<Index> {
    let end = file.seek(SeekFrom::End(0))?;
    let mut all = Parts { file, at: 0, end };
    let ours = all.next()?.is_some_and(|p| p.id == HEAD);
    // It says how long it is once it is finished.
    let segment = all.next()?.filter(|p| ours && p.id == SEGMENT);
    let segment = segment.ok_or_else(|| bad("the file is not a finished one of ours"))?;
    let mut all = all.inside(&segment);
    let (mut tracks, mut marks, mut pieces) = (None, Vec::new(), Vec::new());
    while let Some(part) = all.next()? {
        match part.id {
            TRACKS => tracks = parse(&all.data(&part)?),
            CHAPTERS => marks = chapters(&all.data(&part)?),
            CLUSTER_ID => cluster(&mut all.inside(&part), &mut pieces)?,
            _ => {}
        }
    }
    let (video, config, audio) = tracks.ok_or_else(|| bad("the file does not say what it has"))?;
    Ok(Index {
        form: Form::Mkv,
        video,
        config,
        audio,
        pieces,
        marks,
    })
}

impl<F: Read + Seek> Parts<'_, F> {
    fn data(&mut self, part: &Part) -> io::Result<Vec<u8>> {
        let mut own = Vec::new();
        self.file.seek(SeekFrom::Start(part.data))?;
        let long = part.size.min(MOST);
        self.file.by_ref().take(long).read_to_end(&mut own)?;
        Ok(own)
    }
}

/// The pictures and the sound of a cluster.
fn cluster<F: Read + Seek>(own: &mut Parts<F>, out: &mut Vec<Piece>) -> io::Result<()> {
    let from = own.time()?;
    while let Some(part) = own.next()? {
        if part.id != BLOCK || part.size < 4 {
            continue;
        }
        let mut head = [0; 4];
        own.file.seek(SeekFrom::Start(part.data))?;
        own.file.read_exact(&mut head)?;
        let [track, a, b, says] = head;
        let track = usize::from(track & 0x7F).saturating_sub(1);
        out.push(Piece {
            track,
            time: (from + i64::from(i16::from_be_bytes([a, b]))) * TICK,
            key: track == 0 && says & 0x80 != 0,
            at: part.data + 4,
            size: (part.size - 4) as u32,
        });
    }
    Ok(())
}

/// The elements in `b`, one after the other.
fn elements(b: &[u8]) -> Vec<(u32, &[u8])> {
    let mut file = Cursor::new(b);
    let mut parts = Parts {
        file: &mut file,
        at: 0,
        end: b.len() as u64,
    };
    let mut out = Vec::new();
    while let Ok(Some(p)) = parts.next() {
        out.push((p.id, &b[p.data as usize..(p.data + p.size) as usize]));
    }
    out
}

fn find(b: &[u8], id: u32) -> Option<&[u8]> {
    elements(b).into_iter().find(|e| e.0 == id).map(|e| e.1)
}

fn number(b: &[u8], id: u32) -> Option<u64> {
    let own = find(b, id).filter(|own| own.len() <= 8)?;
    Some(own.iter().fold(0, |n, b| n << 8 | u64::from(*b)))
}

fn float(b: &[u8], id: u32) -> Option<f64> {
    Some(f64::from_be_bytes(*find(b, id)?.first_chunk()?))
}

type Tracks = (VideoParams, Vec<u8>, Vec<AudioParams>);

fn parse(tracks: &[u8]) -> Option<Tracks> {
    let (mut video, mut audio) = (None, Vec::new());
    for (_, own) in elements(tracks).into_iter().filter(|e| e.0 == 0xAE) {
        if let Some(sound) = find(own, 0xE1) {
            let name = std::str::from_utf8(find(own, 0x536E)?).ok()?;
            let rate = float(sound, 0xB5)? as u32;
            audio.push(movie::sound(name, rate, number(sound, 0x9F)? as u16));
            continue;
        }
        let picture = find(own, 0xE0)?;
        let codec = movie::codec(find(own, 0x86)?)?;
        let colour = find(picture, 0x55B0);
        let hdr = colour.filter(|c| number(c, 0x55BA) == Some(16));
        let params = VideoParams {
            width: number(picture, 0xB0)? as u32,
            height: number(picture, 0xBA)? as u32,
            codec,
            colour: hdr.map_or(Colour::Sdr, |c| {
                Colour::Hdr(light(c).unwrap_or(Light::NONE))
            }),
        };
        video = Some((params, find(own, 0x63A2)?.to_vec()));
    }
    let (params, config) = video?;
    Some((params, config, audio))
}

fn light(colour: &[u8]) -> Option<Light> {
    let own = find(colour, 0x55D0)?;
    let v = |i: u32| float(own, 0x55D1 + i).map(|v| v as f32);
    let place = |i: u32| Some((v(2 * i)?, v(2 * i + 1)?));
    Some(Light {
        primaries: [place(0)?, place(1)?, place(2)?, place(3)?],
        most: v(8)?,
        least: v(9)?,
        whole: number(colour, 0x55BD)? as f32,
    })
}

fn chapters(own: &[u8]) -> Vec<i64> {
    let atoms = find(own, 0x45B9).map(elements).unwrap_or_default();
    let atoms = atoms.into_iter().filter(|e| e.0 == 0xB6);
    let times = atoms.filter_map(|(_, atom)| number(atom, 0x91));
    times.map(|ns| (ns / 100) as i64).collect()
}
