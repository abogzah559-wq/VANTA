//! A video that VANTA made, read back (`05` C6): where each of its pictures
//! and pieces of sound is, for a part of it to be copied into a file of its
//! own as it is, without being encoded again.
//!
//! A picture is made of the one before it, so a part copied begins with a
//! key frame; it may end anywhere. One that begins between two needs the
//! pictures up to the next key frame made again ([`Movie::copy`] takes
//! them).

use crate::codec::Codec;
use crate::film::{Form, Takes};
use crate::mkv;
use crate::mp4;
use crate::stream::{self, bad, AudioParams, VideoParams};
use std::io::{self, Read, Seek, SeekFrom};

/// A picture, or a piece of sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Piece {
    /// 0: the picture; then the sounds.
    pub track: usize,
    /// Against the first picture, 100 ns.
    pub time: i64,
    /// A picture that needs no other.
    pub key: bool,
    pub at: u64,
    pub size: u32,
}

/// What a file says of itself.
pub(crate) struct Index {
    pub form: Form,
    pub video: VideoParams,
    /// What a decoder needs first, as `avcC`, `hvcC` or `av1C` have it.
    pub config: Vec<u8>,
    pub audio: Vec<AudioParams>,
    pub pieces: Vec<Piece>,
    /// Where its chapters begin, 100 ns.
    pub marks: Vec<i64>,
}

/// A picture that was made again: its time against the first one of its
/// file (100 ns), whether it is a key frame, its data as the encoder gave it.
pub type Again = (i64, bool, Vec<u8>);

pub struct Movie<F> {
    file: F,
    index: Index,
    /// What describes the video, as the encoder says it before a key frame.
    sets: Vec<u8>,
    /// How long the video is, 100 ns.
    long: i64,
}

impl<F: Read + Seek> Movie<F> {
    /// Reads what is where. An error for a file that is not one of ours, or
    /// that nobody finished yet.
    pub fn open(mut file: F) -> io::Result<Self> {
        let mut head = [0; 8];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut head)?;
        let mut index = if &head[4..] == b"ftyp" {
            mp4::index_of(&mut file)?
        } else {
            mkv::index_of(&mut file)?
        };
        // Each is read into memory whole, by what the file says of it.
        let size = file.seek(SeekFrom::End(0))?;
        let there = |p: &Piece| {
            p.at.checked_add(p.size.into())
                .is_some_and(|end| end <= size)
        };
        if !index.pieces.iter().all(there) {
            return Err(bad("some of the video is not there"));
        }
        // As they come in a recording; the picture first.
        index.pieces.sort_by_key(|p| (p.time, p.track));
        let mut times = index.pieces.iter().filter(|p| p.track == 0).rev();
        let last = times.next().ok_or_else(|| bad("there is no picture"))?.time;
        // The last lasts as long as the one before it.
        let each = times.next().map_or(0, |p| last - p.time);
        let sets = stream::sets_in(index.video.codec, &index.config)
            .ok_or_else(|| bad("the video does not say what it is"))?;
        Ok(Self {
            file,
            index,
            sets,
            long: last + each,
        })
    }

    pub fn form(&self) -> Form {
        self.index.form
    }

    pub fn video(&self) -> &VideoParams {
        &self.index.video
    }

    pub fn audio(&self) -> &[AudioParams] {
        &self.index.audio
    }

    /// Where its chapters begin, 100 ns.
    pub fn marks(&self) -> &[i64] {
        &self.index.marks
    }

    /// How long it is, 100 ns.
    pub fn long(&self) -> i64 {
        self.long
    }

    fn pictures(&self) -> impl DoubleEndedIterator<Item = &Piece> {
        self.index.pieces.iter().filter(|p| p.track == 0)
    }

    /// The last key frame that is not after `at`.
    pub fn key_before(&self, at: i64) -> i64 {
        let mut keys = self.pictures().rev().filter(|p| p.key);
        keys.find(|p| p.time <= at).map_or(0, |p| p.time)
    }

    /// The first key frame that is not before `at`.
    pub fn key_after(&self, at: i64) -> Option<i64> {
        let mut keys = self.pictures().filter(|p| p.key);
        keys.find(|p| p.time >= at).map(|p| p.time)
    }

    /// When each key frame is.
    pub fn keys(&self) -> Vec<i64> {
        let keys = self.pictures().filter(|p| p.key);
        keys.map(|p| p.time).collect()
    }

    /// The picture that shows at `at`: when it began.
    pub fn picture_at(&self, at: i64) -> i64 {
        let mut all = self.pictures().rev();
        all.find(|p| p.time <= at).map_or(0, |p| p.time)
    }

    /// When each picture from `from` until `to` is.
    pub fn pictures_in(&self, from: i64, to: i64) -> Vec<i64> {
        let times = self.pictures().map(|p| p.time);
        times.filter(|t| (from..to).contains(t)).collect()
    }

    /// Where each picture is.
    #[cfg(test)]
    pub fn places(&self) -> Vec<Piece> {
        self.pictures().copied().collect()
    }

    /// How much of the file is between two moments.
    pub fn bytes(&self, from: i64, to: i64) -> u64 {
        let pieces = self.index.pieces.iter();
        let there = pieces.filter(|p| (from..to).contains(&p.time));
        there.map(|p| u64::from(p.size)).sum()
    }

    /// One piece, as the encoder gave it.
    pub fn read(&mut self, piece: &Piece) -> io::Result<Vec<u8>> {
        let mut data = vec![0; piece.size as usize];
        self.file.seek(SeekFrom::Start(piece.at))?;
        self.file.read_exact(&mut data)?;
        if piece.track != 0 {
            return Ok(data);
        }
        let sets = if piece.key { &self.sets[..] } else { &[] };
        Ok(stream::as_encoded(self.index.video.codec, sets, &data))
    }

    /// Has `out` take what is between `from` and `to`. The pictures begin
    /// with `again`, in the place of those before the first key frame that
    /// is not before `from`; without any, `from` is a key frame.
    pub fn copy(
        &mut self,
        from: i64,
        to: i64,
        again: Vec<Again>,
        out: &mut dyn Takes,
    ) -> io::Result<()> {
        let key = self.key_after(from).unwrap_or(i64::MAX);
        if again.is_empty() && key != from {
            return Err(bad("it begins with no key frame"));
        }
        // Sound begins a little before its picture.
        const BEFORE: i64 = 500_000;
        let kept = |p: &Piece| match p.track {
            0 => p.time >= key && p.time < to,
            _ => p.time >= from - BEFORE && p.time < to,
        };
        let pieces: Vec<Piece> = self.index.pieces.iter().copied().filter(kept).collect();
        let mut again = again.into_iter().filter(|a| a.0 < to).peekable();
        let mut marked = false;
        for piece in &pieces {
            while let Some((time, key, data)) = again.next_if(|a| a.0 <= piece.time) {
                out.video(time, key, &data)?;
            }
            let data = self.read(piece)?;
            match piece.track {
                0 => out.video(piece.time, piece.key, &data)?,
                n => out.sound(n - 1, piece.time, &data)?,
            }
            // Marks count from the first picture that is written.
            if piece.time >= from && !std::mem::replace(&mut marked, true) {
                self.mark(from, to, out);
            }
        }
        for (time, key, data) in again {
            out.video(time, key, &data)?;
        }
        if !marked {
            self.mark(from, to, out);
        }
        Ok(())
    }

    fn mark(&self, from: i64, to: i64, out: &mut dyn Takes) {
        let marks = self.index.marks.iter().filter(|t| (from..to).contains(t));
        marks.for_each(|t| out.mark(*t));
    }
}

/// The sound track a file calls `name`, as we do.
pub(crate) fn sound(name: &str, sample_rate: u32, channels: u16) -> AudioParams {
    let ours = stream::SOUNDS.into_iter().find(|n| *n == name);
    AudioParams {
        name: ours.unwrap_or(stream::SOUNDS[0]),
        sample_rate,
        channels,
    }
}

/// The codec whose name is this in either kind of file.
pub(crate) fn codec(name: &[u8]) -> Option<Codec> {
    match name {
        b"avc1" | b"V_MPEG4/ISO/AVC" => Some(Codec::H264),
        b"hvc1" | b"V_MPEGH/ISO/HEVC" => Some(Codec::Hevc),
        b"av01" | b"V_AV1" => Some(Codec::Av1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkv::MkvWriter;
    use crate::mp4::Mp4Writer;
    use crate::stream::{Colour, Light};
    use std::io::Cursor;

    /// A second in the units used here.
    const S: i64 = 10_000_000;

    type Made = Movie<Cursor<Vec<u8>>>;

    fn sound(name: &'static str) -> AudioParams {
        AudioParams {
            name,
            sample_rate: 48_000,
            channels: 2,
        }
    }

    /// A picture that says which it is, as its encoder gives it.
    fn picture(codec: Codec, n: u8, key: bool) -> Vec<u8> {
        let nal = |body: &[u8]| [&[0, 0, 0, 1][..], body].concat();
        match codec {
            Codec::H264 if key => [
                nal(&[0x67, 100, 0, 40, 9]),
                nal(&[0x68, 0xEE]),
                nal(&[0x65, n, 1]),
            ]
            .concat(),
            Codec::H264 => nal(&[0x41, n, 1]),
            Codec::Hevc => {
                let sps = [
                    0x42, 0x01, 0x01, 0x02, 0x20, 0x00, 0x00, 0x03, 0x00, 0xB0, 0x00, 0x00, 0x03,
                    0x00, 0x00, 0x03, 0x00, 0x7B, 0xA0, 0x03,
                ];
                let sets = [nal(&[0x40, 1, 0x0C, 1]), nal(&sps), nal(&[0x44, 1, 0xC1])];
                let kind = if key { 0x26 } else { 0x02 };
                let own = nal(&[kind, 1, n, 1]);
                if key {
                    [sets.concat(), own].concat()
                } else {
                    own
                }
            }
            Codec::Av1 => {
                let sequence = [
                    0x0A, 0x0B, 0, 0, 0, 0x24, 0xCF, 0x7F, 0x0D, 0xBF, 0xFF, 0x38, 8,
                ];
                let own = [0x32, 0x02, n, 1];
                if key {
                    [&sequence[..], &own].concat()
                } else {
                    own.to_vec()
                }
            }
        }
    }

    fn params(codec: Codec, colour: Colour) -> VideoParams {
        VideoParams {
            width: 2560,
            height: 1440,
            codec,
            colour,
        }
    }

    /// Ten pictures a second for ten seconds, a key frame every two, and two
    /// sounds, one of which begins before the picture and one after.
    fn film(out: &mut dyn Takes, codec: Codec) {
        for n in 0..100i64 {
            let time = 5 * S + n * S / 10;
            let key = n % 20 == 0;
            out.video(time, key, &picture(codec, n as u8, key)).unwrap();
            for (track, late) in [(0, -60_000), (1, 900_000)] {
                // 46.875 of them a second.
                for k in (0..500i64).filter(|k| k * 1024 * 10 / 48_000 == n) {
                    let at = 5 * S + late + k * 1024 * S / 48_000;
                    let own = [track as u8, (k >> 8) as u8, k as u8, 1];
                    out.sound(track, at, &own).unwrap();
                }
            }
            if n == 0 || n == 45 {
                out.mark(time);
            }
        }
    }

    fn made(form: Form, codec: Codec, colour: Colour, f: &dyn Fn(&mut dyn Takes)) -> Made {
        let (out, video) = (Cursor::new(Vec::new()), params(codec, colour));
        let sounds = [sound("Mix"), sound("Microphone")];
        let file = match form {
            Form::Mp4 => {
                let mut w = Mp4Writer::new(out, video, &sounds).unwrap();
                f(&mut w);
                w.finish().unwrap()
            }
            Form::Mkv => {
                let mut w = MkvWriter::new(out, video, &sounds).unwrap();
                f(&mut w);
                w.finish().unwrap()
            }
        };
        Movie::open(file).unwrap()
    }

    fn near(a: i64, b: i64) -> bool {
        // A Matroska file counts in milliseconds.
        (a - b).abs() <= 10_000
    }

    const ALL: [(Form, Codec); 6] = [
        (Form::Mp4, Codec::H264),
        (Form::Mp4, Codec::Hevc),
        (Form::Mp4, Codec::Av1),
        (Form::Mkv, Codec::H264),
        (Form::Mkv, Codec::Hevc),
        (Form::Mkv, Codec::Av1),
    ];

    const HDR: Colour = Colour::Hdr(Light {
        primaries: [(0.64, 0.33), (0.3, 0.6), (0.15, 0.06), (0.3127, 0.329)],
        least: 0.005,
        most: 1000.0,
        whole: 400.0,
    });

    #[test]
    fn what_was_written_is_read_back() {
        for (form, codec) in ALL {
            let colour = if codec == Codec::H264 {
                Colour::Sdr
            } else {
                HDR
            };
            let mut m = made(form, codec, colour, &|out| film(out, codec));
            let v = m.video();
            assert_eq!((v.width, v.height, v.codec), (2560, 1440, codec));
            match (v.colour, colour) {
                (Colour::Sdr, Colour::Sdr) => {}
                (Colour::Hdr(a), Colour::Hdr(b)) => {
                    let of = |l: Light| {
                        let places = l.primaries.into_iter().flat_map(|(x, y)| [x, y]);
                        let all = places.chain([l.least, l.most, l.whole]);
                        all.collect::<Vec<_>>()
                    };
                    let far = of(a)
                        .into_iter()
                        .zip(of(b))
                        .any(|(a, b)| (a - b).abs() > 1e-4);
                    assert!(!far, "{a:?}");
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(m.audio(), [sound("Mix"), sound("Microphone")]);
            assert_eq!(m.form(), form);
            assert!(near(m.long(), 10 * S), "{}", m.long());
            // The mark at the start is where the first chapter begins anyway.
            let marks = m.marks().to_vec();
            assert_eq!(marks.len(), 2, "{marks:?}");
            assert!(marks[0] == 0 && near(marks[1], 45 * S / 10));

            let pieces = m.index.pieces.clone();
            let mut n = [0i64; 3];
            for p in &pieces {
                let data = m.read(p).unwrap();
                let i = n[p.track];
                n[p.track] += 1;
                if p.track == 0 {
                    let key = i % 20 == 0;
                    assert_eq!((p.key, data), (key, picture(codec, i as u8, key)));
                    assert!(near(p.time, i * S / 10));
                } else {
                    let late = [-60_000, 900_000][p.track - 1];
                    let at = (late + i * 1024 * S / 48_000).max(0);
                    assert!(near(p.time.max(0), at), "{i}: {} {at}", p.time);
                    assert_eq!(data, [p.track as u8 - 1, (i >> 8) as u8, i as u8, 1]);
                }
            }
            assert_eq!(n, [100, 469, 469]);
        }
    }

    /// Numbers and their times.
    type Told<N> = Vec<(N, i64)>;

    /// The pictures' numbers and times, and those of the first sound.
    fn told(m: &mut Made) -> (Told<u8>, Told<i64>) {
        let codec = m.video().codec;
        let (mut pictures, mut sounds) = (Vec::new(), Vec::new());
        for p in m.index.pieces.clone() {
            let data = m.read(&p).unwrap();
            match p.track {
                0 => {
                    let n = data[data.len() - 2];
                    assert_eq!(data, picture(codec, n, p.key));
                    pictures.push((n, p.time));
                }
                1 => sounds.push((i64::from(data[1]) << 8 | i64::from(data[2]), p.time)),
                _ => {}
            }
        }
        (pictures, sounds)
    }

    #[test]
    fn a_part_is_copied_as_it_is() {
        for (form, codec) in ALL {
            let m = made(form, codec, Colour::Sdr, &|out| film(out, codec));
            let from = m.key_before(5 * S);
            assert!(near(from, 4 * S));
            let next = m.key_after(5 * S);
            assert!(next.is_some_and(|t| near(t, 6 * S)));
            assert_eq!(m.key_after(9 * S), None);
            let m = std::cell::RefCell::new(m);
            let mut part = made(form, codec, Colour::Sdr, &|out| {
                let mut m = m.borrow_mut();
                m.copy(from, 7 * S, Vec::new(), out).unwrap();
            });
            let (pictures, sounds) = told(&mut part);
            let numbers: Vec<u8> = pictures.iter().map(|p| p.0).collect();
            let want: Vec<u8> = (40..70).collect();
            assert_eq!(numbers, want, "{form:?} {codec:?}");
            assert!(pictures.iter().zip(0..).all(|(p, i)| near(p.1, i * S / 10)));
            // What was heard with a picture is heard with it still.
            for (n, time) in &sounds {
                let was = -60_000 + n * 1024 * S / 48_000;
                assert!((time + from - was).abs() <= 25_000, "{n}: {time}");
            }
            let count = sounds.len() as i64;
            assert!((count - 3 * 48_000 / 1024).abs() <= 1, "{count}");
            // The chapter marked is in it, at its new time.
            assert_eq!(part.marks().len(), 2);
            assert!(near(part.marks()[1], S / 2), "{:?}", part.marks());
        }
    }

    /// The pictures before the next key frame are made again; the rest are
    /// the same ones.
    #[test]
    fn a_part_may_begin_with_pictures_made_again() {
        for (form, codec) in ALL {
            let m = made(form, codec, Colour::Sdr, &|out| film(out, codec));
            let from = m.picture_at(47 * S / 10 + 1000);
            assert!(near(from, 47 * S / 10));
            let m = std::cell::RefCell::new(m);
            let mut part = made(form, codec, Colour::Sdr, &|out| {
                let again = (47..60).map(|n| {
                    let key = n == 47;
                    let own = picture(codec, n as u8 + 100, key);
                    (from + (n - 47) * S / 10, key, own)
                });
                let mut m = m.borrow_mut();
                m.copy(from, 8 * S, again.collect(), out).unwrap();
            });
            let numbers: Vec<u8> = told(&mut part).0.iter().map(|p| p.0).collect();
            let want: Vec<u8> = (147..160).chain(60..80).collect();
            assert_eq!(numbers, want, "{form:?} {codec:?}");
            assert!(near(part.long(), 33 * S / 10));
            // Without them it cannot begin there.
            let mut m = m.borrow_mut();
            let mut out =
                Mp4Writer::new(Cursor::new(Vec::new()), params(codec, Colour::Sdr), &[]).unwrap();
            assert!(m.copy(from, 8 * S, Vec::new(), &mut out).is_err());
        }
    }

    /// Its pieces are read whole: four gigabytes were asked for a file of a
    /// few bytes.
    #[test]
    fn a_piece_that_is_not_in_the_file_is_no_piece() {
        let video = params(Codec::H264, Colour::Sdr);
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &[]).unwrap();
        for i in 0..20 {
            let data = picture(Codec::H264, i, i == 0);
            w.write_video(i64::from(i) * S / 10, i == 0, &data).unwrap();
        }
        let mut file = w.finish().unwrap().into_inner();
        assert!(Movie::open(Cursor::new(file.clone())).is_ok());
        let sizes = file.windows(4).rposition(|w| w == b"stsz").unwrap();
        file[sizes + 20..sizes + 24].fill(0xFF);
        assert!(Movie::open(Cursor::new(file)).is_err());
    }

    #[test]
    fn a_file_that_is_none_of_ours_is_refused() {
        for bytes in [
            &b"RIFF____WEBPVP8 "[..],
            &[0; 64],
            &[0x1A, 0x45, 0xDF, 0xA3, 0x80],
        ] {
            assert!(Movie::open(Cursor::new(bytes.to_vec())).is_err());
        }
        // One that is still being recorded has no index yet.
        let video = params(Codec::H264, Colour::Sdr);
        let mut w = Mp4Writer::new(Cursor::new(Vec::new()), video, &[]).unwrap();
        for n in 0..50 {
            let key = n % 20 == 0;
            let own = picture(Codec::H264, n, key);
            w.write_video(i64::from(n) * S / 10, key, &own).unwrap();
        }
        assert!(Movie::open(w.out).is_err());
    }
}
