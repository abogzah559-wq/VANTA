//! A small MP4 writer for what the capture makes: one H.264 video track and,
//! optionally, one AAC-LC sound track. Samples go straight to the output as
//! they come (a recording can run for hours without being held in memory);
//! the index (`moov`) is written by [`Mp4Writer::finish`].
//!
//! Video arrives as Annex-B (start codes), the way hardware encoders give
//! it; it is stored length-prefixed, with the SPS and PPS moved into the
//! `avcC` box. Times are in 100 ns units, like Media Foundation's.

use std::io::{self, Seek, SeekFrom, Write};

/// Video track timescale (ticks a second).
const VIDEO_SCALE: u64 = 90_000;
/// Samples in one AAC-LC frame.
const AAC_FRAME: u32 = 1024;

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

fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map_or(0, |b| b & 0x1F)
}

/// What the video track needs to know up front.
#[derive(Debug, Clone)]
pub struct VideoParams {
    pub width: u32,
    pub height: u32,
}

/// What the sound track needs to know up front.
#[derive(Debug, Clone)]
pub struct AudioParams {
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

#[derive(Default)]
struct Track {
    /// Each sample's start, in the track's timescale, from the clip's start.
    times: Vec<u64>,
    sizes: Vec<u32>,
    offsets: Vec<u64>,
    /// 1-based numbers of the key samples (video only).
    keys: Vec<u32>,
}

impl Track {
    /// Run-length coded sample durations (`stts`): each sample lasts until
    /// the next; the last as long as the one before it (or `last`).
    fn durations(&self, last: u32) -> Vec<(u32, u32)> {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        let n = self.times.len();
        for i in 0..n {
            let d = if i + 1 < n {
                self.times[i + 1].saturating_sub(self.times[i]).max(1) as u32
            } else if n > 1 {
                self.times[n - 1].saturating_sub(self.times[n - 2]).max(1) as u32
            } else {
                last
            };
            match runs.last_mut() {
                Some((count, dur)) if *dur == d => *count += 1,
                _ => runs.push((1, d)),
            }
        }
        runs
    }

    fn duration(&self, last: u32) -> u64 {
        self.durations(last)
            .iter()
            .map(|&(c, d)| u64::from(c) * u64::from(d))
            .sum()
    }
}

/// Writes one MP4 file.
pub struct Mp4Writer<W: Write + Seek> {
    out: W,
    video: VideoParams,
    audio: Option<AudioParams>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    v: Track,
    a: Track,
    /// The first video sample's time (100 ns): the clip's zero.
    start: Option<i64>,
    mdat_at: u64,
    pos: u64,
}

impl<W: Write + Seek> Mp4Writer<W> {
    pub fn new(mut out: W, video: VideoParams, audio: Option<AudioParams>) -> io::Result<Self> {
        let mut head = Vec::new();
        boxed(&mut head, b"ftyp", |b| {
            b.extend_from_slice(b"isom");
            b.extend_from_slice(&512u32.to_be_bytes());
            for brand in [b"isom", b"iso2", b"avc1", b"mp41"] {
                b.extend_from_slice(brand);
            }
        });
        let mdat_at = head.len() as u64;
        // A 64-bit `mdat`: its size is filled in by `finish`.
        head.extend_from_slice(&1u32.to_be_bytes());
        head.extend_from_slice(b"mdat");
        head.extend_from_slice(&0u64.to_be_bytes());
        out.write_all(&head)?;
        Ok(Self {
            out,
            video,
            audio,
            sps: None,
            pps: None,
            v: Track::default(),
            a: Track::default(),
            start: None,
            mdat_at,
            pos: head.len() as u64,
        })
    }

    /// Adds one encoded video frame (Annex-B). Frames before the first key
    /// frame are dropped: nothing could decode them.
    pub fn write_video(&mut self, time: i64, key: bool, annexb: &[u8]) -> io::Result<()> {
        if self.start.is_none() && !key {
            return Ok(());
        }
        let mut sample = Vec::with_capacity(annexb.len() + 16);
        for nal in nal_units(annexb) {
            match nal_type(nal) {
                7 => self.sps = Some(nal.to_vec()),
                8 => self.pps = Some(nal.to_vec()),
                9 => {} // access unit delimiter
                _ => {
                    sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                    sample.extend_from_slice(nal);
                }
            }
        }
        if sample.is_empty() {
            return Ok(());
        }
        let start = *self.start.get_or_insert(time);
        let t = (time - start).max(0) as u64 * VIDEO_SCALE / 10_000_000;
        // Never back in time (a stray timestamp would make a negative duration).
        let t = t.max(self.v.times.last().map_or(0, |&l| l + 1));
        self.v.times.push(t);
        self.v.sizes.push(sample.len() as u32);
        self.v.offsets.push(self.pos);
        if key {
            self.v.keys.push(self.v.times.len() as u32);
        }
        self.out.write_all(&sample)?;
        self.pos += sample.len() as u64;
        Ok(())
    }

    /// Adds one raw AAC frame (no ADTS header). Sound before the first
    /// video frame is dropped, so both tracks start together.
    pub fn write_audio(&mut self, time: i64, frame: &[u8]) -> io::Result<()> {
        let (Some(audio), Some(start)) = (&self.audio, self.start) else {
            return Ok(());
        };
        if time < start || frame.is_empty() {
            return Ok(());
        }
        let rate = u64::from(audio.sample_rate);
        let t = if self.a.times.is_empty() {
            (time - start) as u64 * rate / 10_000_000
        } else {
            // AAC frames follow each other without gaps.
            self.a.times[self.a.times.len() - 1] + u64::from(AAC_FRAME)
        };
        self.a.times.push(t);
        self.a.sizes.push(frame.len() as u32);
        self.a.offsets.push(self.pos);
        self.out.write_all(frame)?;
        self.pos += frame.len() as u64;
        Ok(())
    }

    /// How long the video written so far runs, in 100 ns units.
    pub fn video_duration(&self) -> i64 {
        (self.v.duration(3000) * 10_000_000 / VIDEO_SCALE) as i64
    }

    /// Writes the index and returns the output. A file without a single
    /// video frame (or without SPS/PPS) is an error.
    pub fn finish(mut self) -> io::Result<W> {
        let (Some(sps), Some(pps)) = (self.sps.take(), self.pps.take()) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "no video key frame was written",
            ));
        };
        if self.v.times.is_empty() || sps.len() < 4 {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "no video"));
        }
        let mdat_size = self.pos - self.mdat_at;
        let moov = self.moov(&sps, &pps);
        self.out.write_all(&moov)?;
        self.out.seek(SeekFrom::Start(self.mdat_at + 8))?;
        self.out.write_all(&mdat_size.to_be_bytes())?;
        self.out.seek(SeekFrom::End(0))?;
        self.out.flush()?;
        Ok(self.out)
    }

    fn moov(&self, sps: &[u8], pps: &[u8]) -> Vec<u8> {
        let video_ms = self.v.duration(3000) * 1000 / VIDEO_SCALE;
        let audio_ms = self.audio.as_ref().map_or(0, |a| {
            self.a.duration(AAC_FRAME) * 1000 / u64::from(a.sample_rate)
        });
        let movie_ms = video_ms.max(audio_ms) as u32;
        let with_audio = self.audio.is_some() && !self.a.times.is_empty();
        let mut moov = Vec::new();
        boxed(&mut moov, b"moov", |b| {
            full(b, b"mvhd", 0, 0, |b| {
                b.extend_from_slice(&[0; 8]); // creation, modification
                b.extend_from_slice(&1000u32.to_be_bytes());
                b.extend_from_slice(&movie_ms.to_be_bytes());
                b.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
                b.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
                b.extend_from_slice(&[0; 10]);
                matrix(b);
                b.extend_from_slice(&[0; 24]);
                b.extend_from_slice(&(if with_audio { 3u32 } else { 2 }).to_be_bytes());
            });
            self.video_trak(b, sps, pps, video_ms as u32);
            if let (true, Some(audio)) = (with_audio, &self.audio) {
                self.audio_trak(b, audio, audio_ms as u32);
            }
        });
        moov
    }

    fn video_trak(&self, b: &mut Vec<u8>, sps: &[u8], pps: &[u8], ms: u32) {
        let (w, h) = (self.video.width, self.video.height);
        boxed(b, b"trak", |b| {
            tkhd(b, 1, ms, 0, w, h);
            boxed(b, b"mdia", |b| {
                mdhd(b, VIDEO_SCALE as u32, self.v.duration(3000) as u32);
                hdlr(b, b"vide", "VideoHandler");
                boxed(b, b"minf", |b| {
                    full(b, b"vmhd", 0, 1, |b| b.extend_from_slice(&[0; 8]));
                    dinf(b);
                    boxed(b, b"stbl", |b| {
                        full(b, b"stsd", 0, 0, |b| {
                            b.extend_from_slice(&1u32.to_be_bytes());
                            boxed(b, b"avc1", |b| {
                                b.extend_from_slice(&[0; 6]);
                                b.extend_from_slice(&1u16.to_be_bytes());
                                b.extend_from_slice(&[0; 16]);
                                b.extend_from_slice(&(w as u16).to_be_bytes());
                                b.extend_from_slice(&(h as u16).to_be_bytes());
                                b.extend_from_slice(&0x0048_0000u32.to_be_bytes());
                                b.extend_from_slice(&0x0048_0000u32.to_be_bytes());
                                b.extend_from_slice(&[0; 4]);
                                b.extend_from_slice(&1u16.to_be_bytes());
                                b.extend_from_slice(&[0; 32]);
                                b.extend_from_slice(&0x0018u16.to_be_bytes());
                                b.extend_from_slice(&0xFFFFu16.to_be_bytes());
                                boxed(b, b"avcC", |b| avcc(b, sps, pps));
                            });
                        });
                        stts(b, &self.v.durations(3000));
                        full(b, b"stss", 0, 0, |b| {
                            b.extend_from_slice(&(self.v.keys.len() as u32).to_be_bytes());
                            for k in &self.v.keys {
                                b.extend_from_slice(&k.to_be_bytes());
                            }
                        });
                        tables(b, &self.v);
                    });
                });
            });
        });
    }

    fn audio_trak(&self, b: &mut Vec<u8>, audio: &AudioParams, ms: u32) {
        boxed(b, b"trak", |b| {
            tkhd(b, 2, ms, 0x0100, 0, 0);
            boxed(b, b"mdia", |b| {
                mdhd(b, audio.sample_rate, self.a.duration(AAC_FRAME) as u32);
                hdlr(b, b"soun", "SoundHandler");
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
                        stts(b, &self.a.durations(AAC_FRAME));
                        tables(b, &self.a);
                    });
                });
            });
        });
    }
}

/// Writes a box: size, type, then what `body` adds.
fn boxed(out: &mut Vec<u8>, kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) {
    let at = out.len();
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(kind);
    body(out);
    let size = (out.len() - at) as u32;
    out[at..at + 4].copy_from_slice(&size.to_be_bytes());
}

/// A box with a version and flags.
fn full(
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

fn tkhd(b: &mut Vec<u8>, id: u32, ms: u32, volume: u16, w: u32, h: u32) {
    // Enabled, in the movie, in the preview.
    full(b, b"tkhd", 0, 3, |b| {
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&id.to_be_bytes());
        b.extend_from_slice(&[0; 4]);
        b.extend_from_slice(&ms.to_be_bytes());
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&[0; 4]); // layer, alternate group
        b.extend_from_slice(&volume.to_be_bytes());
        b.extend_from_slice(&[0; 2]);
        matrix(b);
        b.extend_from_slice(&(w << 16).to_be_bytes());
        b.extend_from_slice(&(h << 16).to_be_bytes());
    });
}

fn mdhd(b: &mut Vec<u8>, scale: u32, duration: u32) {
    full(b, b"mdhd", 0, 0, |b| {
        b.extend_from_slice(&[0; 8]);
        b.extend_from_slice(&scale.to_be_bytes());
        b.extend_from_slice(&duration.to_be_bytes());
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

/// `stsc`, `stsz` and `co64`: every sample is its own chunk.
fn tables(b: &mut Vec<u8>, t: &Track) {
    full(b, b"stsc", 0, 0, |b| {
        b.extend_from_slice(&1u32.to_be_bytes());
        for v in [1u32, 1, 1] {
            b.extend_from_slice(&v.to_be_bytes());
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
        b.extend_from_slice(&(t.offsets.len() as u32).to_be_bytes());
        for o in &t.offsets {
            b.extend_from_slice(&o.to_be_bytes());
        }
    });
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn nal_units_split_both_start_code_lengths() {
        let data = [
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4, 5,
        ];
        let nals = nal_units(&data);
        assert_eq!(nals, vec![&[0x67, 1, 2][..], &[0x68, 3], &[0x65, 4, 5]]);
    }

    #[test]
    fn aac_config_for_48k_stereo() {
        let a = AudioParams {
            sample_rate: 48_000,
            channels: 2,
        };
        assert_eq!(a.specific_config(), [0x11, 0x90]);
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
            VideoParams {
                width: 1920,
                height: 1080,
            },
            Some(AudioParams {
                sample_rate: 48_000,
                channels: 2,
            }),
        )
        .unwrap();
        // A delta frame before any key frame is dropped.
        w.write_video(0, false, &frame(false)).unwrap();
        for i in 0..120i64 {
            w.write_video(1_000_000 + i * 166_667, i % 60 == 0, &frame(i % 60 == 0))
                .unwrap();
        }
        for i in 0..90i64 {
            w.write_audio(1_000_000 + i * 213_333, &[0x21, 0x10, 0x05])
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
        // The mdat's 64-bit size runs exactly to the moov.
        let size = u64::from_be_bytes(bytes[32 + 8..32 + 16].try_into().unwrap());
        assert_eq!(
            &bytes[32 + size as usize + 4..32 + size as usize + 8],
            b"moov"
        );
    }

    #[test]
    fn nothing_written_is_an_error() {
        let w = Mp4Writer::new(
            Cursor::new(Vec::new()),
            VideoParams {
                width: 2,
                height: 2,
            },
            None,
        )
        .unwrap();
        assert!(w.finish().is_err());
    }
}
