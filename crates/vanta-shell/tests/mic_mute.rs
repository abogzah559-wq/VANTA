//! `04` S4's done-when: the island's microphone mute
//! (`IAudioEndpointVolume::SetMute`, through [`audio::set_mute`]) makes
//! Windows record silence. Recorded the way Windows' Sound Recorder records
//! (a shared-mode WASAPI capture of the default microphone), into memory
//! only: nothing is saved, and the microphone's mute is put back as it was.
//! A quiet tone plays meanwhile, so the microphone has something to hear.
//! The driver's effects (echo cancelling, noise suppression) take the
//! speakers' sound out of what apps record, so that the microphone hears
//! it is shown by a raw recording (without the effects); muted, the raw
//! recording is digital silence and what apps record is at most the
//! effects' own floor, without the tone.
//! Run by hand on a computer with a microphone and speakers:
//! `cargo test -p vanta-shell --test mic_mute -- --ignored --nocapture`.
#![cfg(windows)]
#![allow(unsafe_code)]

use std::f64::consts::TAU;
use std::time::{Duration, Instant};

use vanta_shell::audio::{self, Flow};
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, AudioCategory_Other, AudioClientProperties, IAudioCaptureClient,
    IAudioClient, IAudioClient2, IMMDeviceEnumerator, MMDeviceEnumerator, PlaySoundW,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMOPTIONS_RAW, SND_ASYNC,
    SND_LOOP, SND_MEMORY, WAVEFORMATEX,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
};

/// The tone's pitch.
const PITCH: f64 = 1000.0;

/// A tone of [`PITCH`] playing on the default output until dropped.
struct Tone(#[allow(dead_code)] Vec<u8>);

impl Tone {
    fn play() -> Self {
        const RATE: u32 = 48_000;
        let samples: Vec<i16> = (0..RATE)
            .map(|i| {
                // In bursts (a fifth of a second on, one off): noise
                // suppression keeps what comes and goes.
                let on = (i / (RATE / 5)).is_multiple_of(2);
                let s = (f64::from(i) * TAU * PITCH / f64::from(RATE)).sin() * 0.25;
                (if on { s } else { 0.0 } * 32767.0) as i16
            })
            .collect();
        let data = (samples.len() * 2) as u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
        wav.extend_from_slice(&1u16.to_le_bytes()); // mono
        wav.extend_from_slice(&RATE.to_le_bytes());
        wav.extend_from_slice(&(RATE * 2).to_le_bytes());
        wav.extend_from_slice(&2u16.to_le_bytes());
        wav.extend_from_slice(&16u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data.to_le_bytes());
        for s in samples {
            wav.extend_from_slice(&s.to_le_bytes());
        }
        // SAFETY: the sound is in memory that lives until the tone stops.
        let ok = unsafe {
            PlaySoundW(
                PCWSTR(wav.as_ptr().cast()),
                None,
                SND_MEMORY | SND_ASYNC | SND_LOOP,
            )
        };
        assert!(ok.as_bool(), "the tone did not play");
        std::thread::sleep(Duration::from_millis(300));
        Self(wav)
    }
}

impl Drop for Tone {
    fn drop(&mut self) {
        // SAFETY: stops what plays.
        let _ = unsafe { PlaySoundW(PCWSTR::null(), None, SND_ASYNC) };
    }
}

/// What a recording held.
#[derive(Debug)]
struct Heard {
    packets: u32,
    /// Packets Windows marked silent.
    silent: u32,
    /// The loudest sample, 0 to 1.
    loudest: f32,
    /// The tone's amplitude in it (the first channel), 0 to 1.
    tone: f64,
}

/// `seconds` of the default microphone; `raw`: without the effects
/// Windows and the driver apply to recordings (noise suppression).
fn record(seconds: f32, raw: bool) -> Heard {
    // SAFETY: COM and WASAPI calls on this thread, in order; the buffers
    // Windows lends are read within their size and given back at once.
    unsafe {
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = devices.GetDefaultAudioEndpoint(eCapture, eConsole).unwrap();
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
        if raw {
            let two: IAudioClient2 = windows::core::Interface::cast(&client).unwrap();
            two.SetClientProperties(&AudioClientProperties {
                cbSize: std::mem::size_of::<AudioClientProperties>() as u32,
                bIsOffload: false.into(),
                eCategory: AudioCategory_Other,
                Options: AUDCLNT_STREAMOPTIONS_RAW,
            })
            .unwrap();
        }
        let format = client.GetMixFormat().unwrap();
        let f: WAVEFORMATEX = *format;
        let (bits, channels, rate) = (f.wBitsPerSample, usize::from(f.nChannels), f.nSamplesPerSec);
        // Windows' engine mixes in 32-bit floats.
        assert_eq!(bits, 32, "a mix format of floats");
        client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 1_000_000, 0, format, None)
            .unwrap();
        CoTaskMemFree(Some(format as *const _));
        let capture: IAudioCaptureClient = client.GetService().unwrap();
        client.Start().unwrap();
        let mut heard = Heard {
            packets: 0,
            silent: 0,
            loudest: 0.0,
            tone: 0.0,
        };
        // Goertzel's filter at the tone's pitch.
        let k = 2.0 * (TAU * PITCH / f64::from(rate)).cos();
        let (mut s1, mut s2, mut n) = (0.0f64, 0.0f64, 0u64);
        let end = Instant::now() + Duration::from_secs_f32(seconds);
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
            while capture.GetNextPacketSize().unwrap() > 0 {
                let mut data = std::ptr::null_mut();
                let (mut frames, mut flags) = (0u32, 0u32);
                capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
                    .unwrap();
                heard.packets += 1;
                let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if silent {
                    heard.silent += 1;
                }
                for i in 0..frames as usize {
                    let s = if silent {
                        0.0
                    } else {
                        *(data as *const f32).add(i * channels)
                    };
                    heard.loudest = heard.loudest.max(s.abs());
                    let s0 = f64::from(s) + k * s1 - s2;
                    s2 = s1;
                    s1 = s0;
                    n += 1;
                }
                capture.ReleaseBuffer(frames).unwrap();
            }
        }
        client.Stop().unwrap();
        let power = (s1 * s1 + s2 * s2 - k * s1 * s2).max(0.0);
        heard.tone = 2.0 * power.sqrt() / n.max(1) as f64;
        heard
    }
}

#[test]
#[ignore = "plays a tone and records the microphone for a few seconds (in memory); run by hand"]
fn the_muted_microphone_records_silence() {
    // SAFETY: this thread enters COM for its own calls.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let watch = audio::watch(|_| {});
    let until = |done: &dyn Fn(&audio::State) -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while !done(&audio::latest()) {
            assert!(Instant::now() < end, "the sound was not read");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    until(&|s| s.input.available && s.output.available);
    let state = audio::latest();
    let was = state.input.muted;
    println!(
        "input at {}%, muted {}; output at {}%, muted {}",
        state.input.volume, state.input.muted, state.output.volume, state.output.muted
    );
    let tone = Tone::play();
    if was {
        audio::set_mute(Flow::Input, Some(false)).unwrap();
        until(&|s| !s.input.muted);
    }
    // The microphone hears the tone.
    let on = record(2.0, false);
    println!("on: {on:?}");
    let on_raw = record(2.0, true);
    println!("on, raw: {on_raw:?}");
    audio::set_mute(Flow::Input, Some(true)).unwrap();
    until(&|s| s.input.muted);
    std::thread::sleep(Duration::from_millis(200));
    let muted = record(3.0, false);
    println!("muted: {muted:?}");
    let muted_raw = record(2.0, true);
    println!("muted, raw: {muted_raw:?}");
    drop(tone);
    audio::set_mute(Flow::Input, Some(was)).unwrap();
    until(&|s| s.input.muted == was);
    drop(watch);
    assert!(
        on_raw.tone > 0.001,
        "the microphone did not hear the tone: {on_raw:?}"
    );
    assert!(
        muted.packets > 0 && muted_raw.packets > 0,
        "nothing was recorded"
    );
    // Below -120 dBFS: nothing comes from the device.
    assert!(
        muted_raw.loudest < 1e-6,
        "the muted microphone gave sound: {muted_raw:?}"
    );
    // Below -60 dBFS, and without the tone.
    assert!(
        muted.loudest < 1e-3 && muted.tone < 1e-4,
        "the muted microphone recorded sound: {muted:?}"
    );
}
