//! AAC-LC by Windows' own encoder.

use super::fail;
use crate::sound::{BLOCK, RATE};
use std::mem::ManuallyDrop;
use windows::core::Result;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// The most it takes for two channels, bits a second.
pub const BITRATE: u32 = 192_000;

/// One track's encoder.
pub struct Aac {
    mft: IMFTransform,
    out_size: u32,
    /// Samples given to it, and frames it made.
    fed: i64,
    made: i64,
}

impl Aac {
    pub fn new() -> Result<Self> {
        Self::open().map_err(|e| fail(&format!("AAC encoder: {e}")))
    }

    fn open() -> Result<Self> {
        // SAFETY: Media Foundation set-up on objects created here.
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER)?;
            let kind = |sub, bytes_a_second| -> Result<IMFMediaType> {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, sub)?;
                t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, RATE)?;
                t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
                t.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, bytes_a_second)?;
                Ok(t)
            };
            let pcm = kind(&MFAudioFormat_PCM, RATE * 4)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            let aac = kind(&MFAudioFormat_AAC, BITRATE / 8)?;
            // Raw frames, no ADTS headers.
            aac.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            // Newer Windows wants its output first, older takes either.
            if mft.SetOutputType(0, &aac, 0).is_ok() {
                mft.SetInputType(0, &pcm, 0)?;
            } else {
                mft.SetInputType(0, &pcm, 0)?;
                mft.SetOutputType(0, &aac, 0)?;
            }
            let info = mft.GetOutputStreamInfo(0)?;
            mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            Ok(Self {
                mft,
                out_size: info.cbSize.max(8192),
                fed: 0,
                made: 0,
            })
        }
    }

    /// Encodes the next [`BLOCK`] samples (stereo); gives the frames that
    /// are ready, each as long as a block, with the place of the first
    /// sample of its own: what comes out of a decoder first is half the
    /// frame before it.
    pub fn encode(&mut self, pcm: &[i16]) -> Result<Vec<(i64, Vec<u8>)>> {
        let ticks = |samples: i64| samples * 10_000_000 / i64::from(RATE);
        let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        // SAFETY: a memory buffer filled within its length.
        unsafe {
            let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut to = std::ptr::null_mut();
            buffer.Lock(&mut to, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), to, bytes.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(ticks(self.fed))?;
            sample.SetSampleDuration(ticks(BLOCK as i64))?;
            self.mft.ProcessInput(0, &sample, 0)?;
        }
        self.fed += (pcm.len() / 2) as i64;
        let mut frames = Vec::new();
        while let Some(frame) = self.output()? {
            frames.push((self.made * BLOCK as i64, frame));
            self.made += 1;
        }
        Ok(frames)
    }

    /// The next encoded frame, if one is ready.
    fn output(&self) -> Result<Option<Vec<u8>>> {
        // SAFETY: ProcessOutput into a sample of ours; taken back after.
        unsafe {
            let sample = MFCreateSample()?;
            let buffer = MFCreateMemoryBuffer(self.out_size)?;
            sample.AddBuffer(&buffer)?;
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(Some(sample)),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            let r = self.mft.ProcessOutput(0, &mut buffers, &mut status);
            ManuallyDrop::drop(&mut buffers[0].pSample);
            ManuallyDrop::drop(&mut buffers[0].pEvents);
            match r {
                Ok(()) => {}
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                Err(e) => return Err(e),
            }
            let mut from = std::ptr::null_mut();
            let mut len = 0u32;
            buffer.Lock(&mut from, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(from, len as usize).to_vec();
            buffer.Unlock()?;
            Ok((!data.is_empty()).then_some(data))
        }
    }
}

#[cfg(test)]
mod tests {
    #[path = "../../../../tests/support/heard.rs"]
    mod support;

    use self::support::{heard, mark, marks, MARK};
    use super::*;
    use crate::mp4::{AudioParams, Colour, Mp4Writer, VideoParams};
    use crate::sound::to_i16;
    use crate::win::encoder::tests::{a_short_video, start};

    /// Windows' own player hears each sound at the picture it was made with,
    /// whenever the first of it came.
    #[test]
    fn a_sound_is_heard_with_its_picture() {
        start();
        let video = a_short_video();
        let path = std::env::temp_dir().join(format!("vanta-test-{}-aac.mp4", std::process::id()));
        // How long before the first picture the sound begins, samples.
        for before in [4_800i64, 4_300, 1_024, 0, -240] {
            let params = VideoParams {
                width: 640,
                height: 360,
                codec: crate::codec::Codec::H264,
                colour: Colour::Sdr,
            };
            let sound = AudioParams {
                name: "Mix",
                sample_rate: RATE,
                channels: 2,
            };
            let file = std::fs::File::create(&path).unwrap();
            let mut out = Mp4Writer::new(file, params, &[sound]).unwrap();
            let start = 50_000_000i64;
            let mut all: Vec<(i64, Option<bool>, Vec<u8>)> = Vec::new();
            for p in &video {
                all.push((start + p.time, Some(p.key), p.data.clone()));
            }
            // A mark every quarter of a second of the video.
            let of = |n: i64| n * i64::from(RATE) / 4 + before;
            let mut aac = Aac::new().unwrap();
            for block in 0..70i64 {
                let pcm = (0..BLOCK as i64).flat_map(|i| {
                    let at = block * BLOCK as i64 + i;
                    let here = (1..5).find(|n| (of(*n)..of(*n) + MARK as i64).contains(&at));
                    let s = here.map_or(0.0, |n| mark((at - of(n)) as usize) * 0.1);
                    [s, s]
                });
                for (place, data) in aac.encode(&to_i16(&pcm.collect::<Vec<_>>())).unwrap() {
                    let time = start + (place - before) * 10_000_000 / i64::from(RATE);
                    all.push((time, None, data));
                }
            }
            all.sort_by_key(|p| p.0);
            for (time, key, data) in all {
                match key {
                    Some(key) => out.write_video(time, key, &data).unwrap(),
                    None => out.write_audio(0, time, &data).unwrap(),
                }
            }
            drop(out.finish().unwrap());
            let (sound, from) = heard(&path, 0);
            let off: Vec<f64> = marks(&sound)
                .into_iter()
                .zip(1..)
                .map(|(at, n)| {
                    let t = from + at as f64 / f64::from(RATE);
                    ((t - f64::from(n) / 4.0) * 1e4).round() / 10.0
                })
                .collect();
            // Windows reads no list of where it begins: half a frame at most.
            assert_eq!(off.len(), 4, "{before}: {off:?}");
            let first = off[0];
            assert!(first.abs() < 10.8, "{before}: {off:?} ms off");
            assert!(off.iter().all(|o| (o - first).abs() < 0.2), "{off:?}");
        }
        let _ = std::fs::remove_file(&path);
    }
}
