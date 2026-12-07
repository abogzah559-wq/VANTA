//! The sound side: what the PC plays (WASAPI loopback on the default
//! output), as 16-bit stereo, encoded to AAC-LC by Windows' own encoder.
//! Loopback gives nothing while nothing plays, so silence is filled in to
//! keep the sound in step with the video.

use super::{clock, fail};
use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::core::{Result, GUID};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CoCreateInstance, CoTaskMemFree, CLSCTX_ALL, CLSCTX_INPROC_SERVER,
};

/// The 32-bit float sample format's GUID (KSDATAFORMAT_SUBTYPE_IEEE_FLOAT).
const IEEE_FLOAT: GUID = GUID::from_u128(0x0000_0003_0000_0010_8000_00aa_0038_9b71);

/// The rate the AAC encoder runs at: Windows' encoder takes only
/// 44.1 kHz or 48 kHz, so a 88.2/96/192 kHz device is brought down to one.
fn encoder_rate(device: u32) -> u32 {
    if device.is_multiple_of(44_100) {
        44_100
    } else {
        48_000
    }
}

/// AAC bitrate, bits a second.
pub const AAC_BITRATE: u32 = 160_000;

/// How often the sound waiting in Windows' buffer (200 ms long) is taken:
/// two AAC frames at a time, a quarter of the wake-ups a 10 ms round costs.
const ROUND: Duration = Duration::from_millis(40);

/// One encoded AAC frame (1024 samples a channel).
pub struct Packet {
    pub time: i64,
    pub data: Vec<u8>,
}

/// The mix format, reduced to what conversion needs.
struct Format {
    rate: u32,
    channels: usize,
    float: bool,
    bits: u16,
}

/// Interleaved device samples → 16-bit stereo.
fn to_stereo_i16(fmt: &Format, data: &[u8], frames: usize, out: &mut Vec<i16>) {
    let ch = fmt.channels.max(1);
    let bytes = usize::from(fmt.bits / 8);
    for f in 0..frames {
        for c in 0..2 {
            let src = (f * ch + c.min(ch - 1)) * bytes;
            let v = if fmt.float && bytes == 4 {
                let s =
                    f32::from_le_bytes([data[src], data[src + 1], data[src + 2], data[src + 3]]);
                (s.clamp(-1.0, 1.0) * 32767.0) as i16
            } else if bytes == 2 {
                i16::from_le_bytes([data[src], data[src + 1]])
            } else if bytes == 4 {
                (i32::from_le_bytes([data[src], data[src + 1], data[src + 2], data[src + 3]]) >> 16)
                    as i16
            } else if bytes == 3 {
                i16::from_le_bytes([data[src + 1], data[src + 2]])
            } else {
                0
            };
            out.push(v);
        }
    }
}

struct Aac {
    mft: IMFTransform,
    out_size: u32,
}

impl Aac {
    fn new(rate: u32) -> Result<Self> {
        // SAFETY: Media Foundation set-up on objects created here.
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER)?;
            let pcm = MFCreateMediaType()?;
            pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            pcm.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            pcm.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            pcm.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4)?;
            pcm.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * 4)?;
            let aac = MFCreateMediaType()?;
            aac.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            aac.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            aac.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            aac.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            aac.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, 2)?;
            aac.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, AAC_BITRATE / 8)?;
            // Raw frames, no ADTS headers.
            aac.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            // The encoder wants its output type first (newer Windows builds
            // refuse the other order); older ones accept either.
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
            })
        }
    }

    fn input(&self, pcm: &[i16], time: i64, duration: i64) -> Result<()> {
        // SAFETY: a memory buffer filled within its length.
        unsafe {
            let bytes = (pcm.len() * 2) as u32;
            let buffer = MFCreateMemoryBuffer(bytes)?;
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(pcm.as_ptr().cast::<u8>(), ptr, bytes as usize);
            buffer.Unlock()?;
            buffer.SetCurrentLength(bytes)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            self.mft.ProcessInput(0, &sample, 0)
        }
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
            let mut ptr = std::ptr::null_mut();
            let mut len = 0u32;
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let data = std::slice::from_raw_parts(ptr, len as usize).to_vec();
            buffer.Unlock()?;
            Ok((!data.is_empty()).then_some(data))
        }
    }
}

/// Runs the sound side until `stop`. `ready` gets the sample rate the
/// encoder runs at.
/// Linear resampling of interleaved stereo from `from` Hz to `to` Hz.
fn resample(input: &[i16], from: u32, to: u32, out: &mut Vec<i16>) {
    if from == to || input.len() < 4 {
        out.extend_from_slice(input);
        return;
    }
    let frames = input.len() / 2;
    let n = (frames as u64 * u64::from(to) / u64::from(from)) as usize;
    for i in 0..n {
        let pos = i as f64 * f64::from(from) / f64::from(to);
        let a = (pos as usize).min(frames - 1);
        let b = (a + 1).min(frames - 1);
        let t = pos - a as f64;
        for c in 0..2 {
            let v = f64::from(input[a * 2 + c]) * (1.0 - t) + f64::from(input[b * 2 + c]) * t;
            out.push(v as i16);
        }
    }
}

/// The microphone, read on its own thread into a short queue of 16-bit
/// stereo at `rate`, for mixing with what the PC plays.
type MicQueue = Arc<Mutex<VecDeque<i16>>>;

fn start_mic(stop: Arc<AtomicBool>, rate: u32) -> Option<MicQueue> {
    let queue: MicQueue = Arc::new(Mutex::new(VecDeque::new()));
    let q = Arc::clone(&queue);
    let (ok_tx, ok_rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("capture-mic".into())
        .spawn(move || {
            // SAFETY: COM on this thread, and WASAPI on objects owned here;
            // every buffer taken is released.
            unsafe {
                let _ = windows::Win32::System::Com::CoInitializeEx(
                    None,
                    windows::Win32::System::Com::COINIT_MULTITHREADED,
                );
                let opened = std::cell::Cell::new(false);
                let run = || -> Result<()> {
                    let devices: IMMDeviceEnumerator =
                        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
                    let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole)?;
                    let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                    let mix = client.GetMixFormat()?;
                    let wf = *mix;
                    let float = if wf.wFormatTag == 0xFFFE {
                        {
                            let ext = std::ptr::read_unaligned(mix.cast::<WAVEFORMATEXTENSIBLE>());
                            let sub: GUID = ext.SubFormat;
                            sub == IEEE_FLOAT
                        }
                    } else {
                        wf.wFormatTag == 3
                    };
                    let fmt = Format {
                        rate: wf.nSamplesPerSec,
                        channels: usize::from(wf.nChannels),
                        float,
                        bits: wf.wBitsPerSample,
                    };
                    client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2_000_000, 0, mix, None)?;
                    CoTaskMemFree(Some(mix.cast()));
                    let capture: IAudioCaptureClient = client.GetService()?;
                    client.Start()?;
                    let _ = ok_tx.send(true);
                    opened.set(true);
                    let mut raw = Vec::new();
                    let mut conv = Vec::new();
                    while !stop.load(Ordering::Relaxed) {
                        if clock::paused() {
                            // Nothing is captured: the microphone is let go.
                            let _ = client.Stop();
                            clock::wait_while_paused();
                            let _ = client.Reset();
                            q.lock().unwrap_or_else(|e| e.into_inner()).clear();
                            client.Start()?;
                        }
                        std::thread::sleep(ROUND);
                        while capture.GetNextPacketSize()? > 0 {
                            let mut data = std::ptr::null_mut();
                            let mut frames = 0u32;
                            let mut flags = 0u32;
                            capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                            raw.clear();
                            if flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null()
                            {
                                raw.resize(frames as usize * 2, 0);
                            } else {
                                let bytes =
                                    frames as usize * fmt.channels * usize::from(fmt.bits / 8);
                                to_stereo_i16(
                                    &fmt,
                                    std::slice::from_raw_parts(data, bytes),
                                    frames as usize,
                                    &mut raw,
                                );
                            }
                            capture.ReleaseBuffer(frames)?;
                            conv.clear();
                            resample(&raw, fmt.rate, rate, &mut conv);
                            let mut q = q.lock().unwrap_or_else(|e| e.into_inner());
                            q.extend(conv.iter().copied());
                            // Never more than half a second behind.
                            let max = rate as usize; // 0.5 s of stereo samples
                            while q.len() > max {
                                q.pop_front();
                            }
                        }
                    }
                    let _ = client.Stop();
                    Ok(())
                };
                // A microphone unplugged or changed mid-capture: the one
                // that is the default now is opened, a second later.
                while run().is_err() && !stop.load(Ordering::Relaxed) {
                    if !opened.get() {
                        let _ = ok_tx.send(false);
                        break;
                    }
                    q.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    std::thread::sleep(Duration::from_secs(1));
                }
            }
        })
        .ok()?;
    ok_rx
        .recv_timeout(Duration::from_secs(3))
        .ok()
        .filter(|ok| *ok)
        .map(|_| queue)
}

/// Adds the microphone (at `gain`) into `pcm`, sample by sample.
fn mix_in(pcm: &mut [i16], mic: &MicQueue, gain: f32) {
    let mut q = mic.lock().unwrap_or_else(|e| e.into_inner());
    // Keep the mic a little behind, so the queue never runs dry mid-block.
    for s in pcm.iter_mut() {
        let Some(m) = q.pop_front() else { break };
        let v = f32::from(*s) + f32::from(m) * gain;
        *s = v.clamp(-32768.0, 32767.0) as i16;
    }
}

/// What the PC plays, as Windows hands it over: the default output opened
/// for loopback (not started yet), and the shape of its samples.
///
/// # Safety
/// COM must be initialised on the calling thread.
unsafe fn open_loopback() -> Result<(IAudioClient, IAudioCaptureClient, Format)> {
    // SAFETY: WASAPI set-up on objects owned here; the mix format is read
    // while it is alive and freed once.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let mix = client.GetMixFormat()?;
        let wf = *mix;
        let float = if wf.wFormatTag == 0xFFFE {
            let ext = std::ptr::read_unaligned(mix.cast::<WAVEFORMATEXTENSIBLE>());
            let sub: GUID = ext.SubFormat;
            sub == IEEE_FLOAT
        } else {
            wf.wFormatTag == 3
        };
        let fmt = Format {
            rate: wf.nSamplesPerSec,
            channels: usize::from(wf.nChannels),
            float,
            bits: wf.wBitsPerSample,
        };
        let made = client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            2_000_000,
            0,
            mix,
            None,
        );
        CoTaskMemFree(Some(mix.cast()));
        made?;
        let capture: IAudioCaptureClient = client.GetService()?;
        Ok((client, capture, fmt))
    }
}

/// Runs the sound side until `stop`. `ready` gets the sample rate the
/// encoder runs at. `mic` mixes the default microphone in at that gain.
pub fn run(
    stop: &Arc<AtomicBool>,
    system: bool,
    mic: Option<f32>,
    ready: impl FnOnce(u32),
    mut sink: impl FnMut(Packet),
) -> Result<()> {
    // SAFETY: WASAPI set-up and the capture loop on objects owned here;
    // every buffer taken from the capture client is released.
    unsafe {
        let (mut client, mut capture, mut fmt) = open_loopback()?;
        let enc = encoder_rate(fmt.rate);
        let aac = Aac::new(enc).map_err(|e| fail(&format!("AAC encoder: {e}")))?;
        let mic_queue = mic.and_then(|gain| start_mic(Arc::clone(stop), enc).map(|q| (q, gain)));
        ready(enc);
        client.Start()?;

        let rate = i64::from(enc);
        let mut raw: Vec<i16> = Vec::new();
        let start = clock::now();
        // Samples (a channel) handed to the encoder so far.
        let mut fed: i64 = 0;
        let mut frames_out: i64 = 0;
        let mut pcm: Vec<i16> = Vec::with_capacity(48_000);
        let block = 1024usize;
        let mut reopen_at = std::time::Instant::now();
        while !stop.load(Ordering::Relaxed) {
            if clock::paused() {
                // The capture's clock stands still: no sound is taken, and
                // what Windows still holds from before is dropped.
                let _ = client.Stop();
                clock::wait_while_paused();
                let _ = client.Reset();
                let _ = client.Start();
            }
            std::thread::sleep(ROUND);
            let mut take = || -> Result<()> {
                loop {
                    let n = capture.GetNextPacketSize()?;
                    if n == 0 {
                        return Ok(());
                    }
                    let mut data = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    let mut qpc = 0u64;
                    capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
                    // Where this packet belongs on the shared clock.
                    let at = ((clock::of(qpc as i64) - start).max(0) * rate) / 10_000_000;
                    let queued = fed + (pcm.len() / 2) as i64;
                    // Sound from a pause that began a moment ago, or from
                    // before one that just ended: not part of the capture
                    // (kept, it would push the sound late a little each time).
                    if clock::paused() || at + rate / 25 < queued {
                        capture.ReleaseBuffer(frames)?;
                        continue;
                    }
                    if at > queued + rate / 50 {
                        // A gap (nothing played): silence up to here.
                        pcm.resize(pcm.len() + 2 * (at - queued) as usize, 0);
                    }
                    let silent = flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0;
                    if silent || data.is_null() || !system {
                        let n = u64::from(frames) * u64::from(enc) / u64::from(fmt.rate.max(1));
                        pcm.resize(pcm.len() + 2 * n as usize, 0);
                    } else {
                        let bytes = frames as usize * fmt.channels * usize::from(fmt.bits / 8);
                        let slice = std::slice::from_raw_parts(data, bytes);
                        if fmt.rate == enc {
                            to_stereo_i16(&fmt, slice, frames as usize, &mut pcm);
                        } else {
                            raw.clear();
                            to_stereo_i16(&fmt, slice, frames as usize, &mut raw);
                            resample(&raw, fmt.rate, enc, &mut pcm);
                        }
                    }
                    capture.ReleaseBuffer(frames)?;
                }
            };
            // The output went away (headphones unplugged, another one
            // chosen): what is the default now is opened, looked for once a
            // second; until then silence keeps the sound in step below.
            if take().is_err() && std::time::Instant::now() >= reopen_at {
                reopen_at = std::time::Instant::now() + Duration::from_secs(1);
                if let Ok(next) = open_loopback() {
                    if next.0.Start().is_ok() {
                        (client, capture, fmt) = next;
                    }
                }
            }
            // Nothing playing: keep the clock moving with silence, a little
            // behind real time so late packets still fit.
            let due = ((clock::now() - start) * rate) / 10_000_000 - rate / 10;
            let queued = fed + (pcm.len() / 2) as i64;
            if due > queued {
                pcm.resize(pcm.len() + 2 * (due - queued) as usize, 0);
            }
            // Whole blocks to the encoder.
            let whole = (pcm.len() / 2 / block) * block;
            if whole > 0 {
                if let Some((q, gain)) = &mic_queue {
                    mix_in(&mut pcm[..whole * 2], q, *gain);
                }
                aac.input(
                    &pcm[..whole * 2],
                    fed * 10_000_000 / rate,
                    whole as i64 * 10_000_000 / rate,
                )?;
                pcm.drain(..whole * 2);
                fed += whole as i64;
                while let Some(data) = aac.output()? {
                    let time = start + frames_out * 1024 * 10_000_000 / rate;
                    frames_out += 1;
                    sink(Packet { time, data });
                }
            }
        }
        let _ = client.Stop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_surround_becomes_16_bit_stereo() {
        let fmt = Format {
            rate: 48_000,
            channels: 6,
            float: true,
            bits: 32,
        };
        let mut data = Vec::new();
        for v in [0.5f32, -0.5, 0.1, 0.1, 0.1, 0.1] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        let mut out = Vec::new();
        to_stereo_i16(&fmt, &data, 1, &mut out);
        assert_eq!(out, vec![16383, -16383]);
    }

    #[test]
    fn resampling_keeps_the_length_in_time() {
        let input: Vec<i16> = (0..441 * 2).map(|i| (i / 2) as i16).collect();
        let mut out = Vec::new();
        resample(&input, 44_100, 48_000, &mut out);
        assert_eq!(out.len(), 480 * 2);
        assert_eq!(out[0], 0);
    }

    #[test]
    fn high_device_rates_encode_at_a_supported_rate() {
        assert_eq!(encoder_rate(48_000), 48_000);
        assert_eq!(encoder_rate(96_000), 48_000);
        assert_eq!(encoder_rate(192_000), 48_000);
        assert_eq!(encoder_rate(44_100), 44_100);
        assert_eq!(encoder_rate(88_200), 44_100);
    }

    #[test]
    fn mono_is_copied_to_both_sides() {
        let fmt = Format {
            rate: 44_100,
            channels: 1,
            float: false,
            bits: 16,
        };
        let mut out = Vec::new();
        to_stereo_i16(&fmt, &1000i16.to_le_bytes(), 1, &mut out);
        assert_eq!(out, vec![1000, 1000]);
    }
}
