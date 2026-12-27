//! The microphone heard by VANTA itself (`06` M5): for the page's meters,
//! thrown away; for ten seconds, to compare it raw and processed; and at
//! once, for whoever wants to hear themselves. Nothing of it is written
//! anywhere. Each runs on a thread of its own and ends when let go of.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use vanta_audio::wav::Wav;
use windows::core::{Result, HSTRING};
use windows::Win32::Foundation::{CloseHandle, E_NOTIMPL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// A stream's buffer, in 100-nanosecond steps: a fifth of a second.
const BUFFER: i64 = 2_000_000;
/// The longest wait for a stream before it is looked whether to end.
const WAIT: u32 = 100;
/// So much sound waits to be played when one hears oneself, ms: less is
/// heard sooner, and breaks.
const AHEAD: u32 = 30;

const FLOAT: u16 = 3;
const EXTENSIBLE: u16 = 0xFFFE;

/// COM on a thread, as long as this lives.
pub(super) struct Com(bool);

impl Com {
    pub(super) fn begin() -> Com {
        // SAFETY: balanced by the drop.
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the call above.
            unsafe { CoUninitialize() };
        }
    }
}

/// An event a stream sets when there is something to do.
struct Bell(HANDLE);

impl Bell {
    fn new() -> Result<Bell> {
        // SAFETY: a new event, set back by whoever waits.
        unsafe { CreateEventW(None, false, false, None) }.map(Bell)
    }

    fn wait(&self) -> bool {
        // SAFETY: open as long as this is.
        unsafe { WaitForSingleObject(self.0, WAIT) == WAIT_OBJECT_0 }
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        // SAFETY: made above, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn devices() -> Result<IMMDeviceEnumerator> {
    // SAFETY: COM is on this thread ([`Com`]).
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// The microphone's sound, as it comes to any program.
pub(super) struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    bell: Bell,
    pub rate: u32,
    pub channels: u16,
}

impl Capture {
    pub(super) fn of(guid: &str) -> Result<Capture> {
        // Windows' name for a microphone: `0.0.1` is "records".
        let id = HSTRING::from(format!("{{0.0.1.00000000}}.{guid}"));
        let bell = Bell::new()?;
        // SAFETY: COM calls on this thread; the format is Windows' own and
        // freed after its only use.
        unsafe {
            let client: IAudioClient = devices()?.GetDevice(&id)?.Activate(CLSCTX_ALL, None)?;
            let format = client.GetMixFormat()?;
            let (rate, channels, floats) = of_format(format);
            let begun = client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                BUFFER,
                0,
                format,
                None,
            );
            CoTaskMemFree(Some(format.cast_const().cast()));
            begun?;
            if !floats {
                return Err(E_NOTIMPL.into());
            }
            client.SetEventHandle(bell.0)?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(Capture {
                client,
                capture,
                bell,
                rate,
                channels,
            })
        }
    }

    /// Hands on what came; false once Windows took the stream away.
    pub(super) fn read(&self, mut with: impl FnMut(&[f32])) -> bool {
        self.bell.wait();
        let silent = AUDCLNT_BUFFERFLAGS_SILENT.0 as u32;
        let mut nothing = Vec::new();
        // SAFETY: each buffer is read as long as Windows says it is, of
        // floats (`of`), and given back whole.
        unsafe {
            loop {
                match self.capture.GetNextPacketSize() {
                    Ok(0) => return true,
                    Ok(_) => {}
                    Err(_) => return false,
                }
                let (mut data, mut got, mut flags) = (std::ptr::null_mut(), 0, 0);
                let read = self
                    .capture
                    .GetBuffer(&mut data, &mut got, &mut flags, None, None);
                if read.is_err() {
                    return false;
                }
                let len = got as usize * usize::from(self.channels);
                if flags & silent != 0 || data.is_null() {
                    nothing.resize(len, 0.0);
                    with(&nothing);
                } else {
                    with(std::slice::from_raw_parts(data.cast::<f32>(), len));
                }
                if self.capture.ReleaseBuffer(got).is_err() {
                    return false;
                }
            }
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // SAFETY: a stream this made.
        let _ = unsafe { self.client.Stop() };
    }
}

/// A format's rate and channels, and whether its samples are floats of 32
/// bits, as those of Windows' mixer are.
///
/// # Safety
/// `format` is one Windows gave.
unsafe fn of_format(format: *const WAVEFORMATEX) -> (u32, u16, bool) {
    // SAFETY: the caller's; the longer one is read only when it says so.
    unsafe {
        let f = format.read_unaligned();
        let tag = match f.wFormatTag {
            EXTENSIBLE => {
                let long = format.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned();
                { long.SubFormat }.data1 as u16
            }
            tag => tag,
        };
        let floats = tag == FLOAT && f.wBitsPerSample == 32;
        (f.nSamplesPerSec, f.nChannels, floats)
    }
}

/// Sound to the PC's speakers.
struct Playing {
    client: IAudioClient,
    render: IAudioRenderClient,
    bell: Bell,
    room: u32,
    channels: usize,
}

impl Playing {
    /// Windows brings it to the speakers' own rate and channels.
    fn new(rate: u32, channels: u16) -> Result<Playing> {
        let bell = Bell::new()?;
        let frame = channels * 4;
        let format = WAVEFORMATEX {
            wFormatTag: FLOAT,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * u32::from(frame),
            nBlockAlign: frame,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // SAFETY: COM calls on this thread, each with what the call before
        // gave; the format lives for its call.
        unsafe {
            let device: IMMDevice = devices()?.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                BUFFER,
                0,
                &format,
                None,
            )?;
            client.SetEventHandle(bell.0)?;
            let render: IAudioRenderClient = client.GetService()?;
            let room = client.GetBufferSize()?;
            client.Start()?;
            Ok(Playing {
                client,
                render,
                bell,
                room,
                channels: usize::from(channels),
            })
        }
    }

    /// The frames that wait to be played.
    fn waits(&self) -> Result<u32> {
        // SAFETY: a stream this made.
        unsafe { self.client.GetCurrentPadding() }
    }

    /// Plays as much of `sound` as there is room for; the samples taken.
    fn put(&self, sound: &[f32]) -> Result<usize> {
        let free = self.room.saturating_sub(self.waits()?) as usize;
        let frames = free.min(sound.len() / self.channels);
        if frames == 0 {
            return Ok(0);
        }
        let samples = frames * self.channels;
        // SAFETY: the buffer is as long as it was asked for, and given back
        // whole.
        unsafe {
            let to = self.render.GetBuffer(frames as u32)?.cast::<f32>();
            std::ptr::copy_nonoverlapping(sound.as_ptr(), to, samples);
            self.render.ReleaseBuffer(frames as u32, 0)?;
        }
        Ok(samples)
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        // SAFETY: a stream this made.
        let _ = unsafe { self.client.Stop() };
    }
}

/// Something that runs on a thread, until it is dropped.
pub struct Running(Arc<AtomicBool>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

/// `work` on a thread with COM; it ends once what it is given says so.
fn run(work: impl FnOnce(&AtomicBool) -> Result<()> + Send + 'static) -> Running {
    let stop = Arc::new(AtomicBool::new(false));
    let theirs = Arc::clone(&stop);
    let named = std::thread::Builder::new().name("vanta-microphone-hear".into());
    let begun = named.spawn(move || {
        let _com = Com::begin();
        if let Err(e) = work(&theirs) {
            crate::log::error("microphone", &e);
        }
    });
    if let Err(e) = begun {
        crate::log::error("microphone", &e);
    }
    Running(stop)
}

fn stopped(stop: &AtomicBool) -> bool {
    stop.load(Ordering::Acquire)
}

/// Between two tries to have a stream again that Windows took away.
const AGAIN: Duration = Duration::from_millis(500);

/// Listens to the microphone and throws away what it hears: its meters
/// move. A stream Windows takes away (the microphone went, its rate
/// changed) is opened again.
pub fn listen(guid: String) -> Running {
    run(move |stop| {
        while !stopped(stop) {
            if let Ok(capture) = Capture::of(&guid) {
                while !stopped(stop) && capture.read(|_| ()) {}
            }
            if !stopped(stop) {
                std::thread::sleep(AGAIN);
            }
        }
        Ok(())
    })
}

/// The microphone as it comes for `most`, but for its first `skip`; `done`
/// is told of it on the thread, or that there is none. Dropped, it ends
/// early with what there is.
pub fn record(
    guid: String,
    skip: Duration,
    most: Duration,
    done: impl FnOnce(Option<Wav>) + Send + 'static,
) -> Running {
    run(move |stop| {
        let capture = match Capture::of(&guid) {
            Ok(capture) => capture,
            Err(e) => {
                done(None);
                return Err(e);
            }
        };
        let samples = |long: Duration| {
            (long.as_secs_f32() * capture.rate as f32) as usize * usize::from(capture.channels)
        };
        let (mut left, all) = (samples(skip), samples(most));
        let mut kept = Vec::with_capacity(all);
        while kept.len() < all && !stopped(stop) {
            let goes = capture.read(|sound| {
                let from = left.min(sound.len());
                left -= from;
                let room = all - kept.len();
                kept.extend(sound[from..].iter().take(room));
            });
            if !goes {
                break;
            }
        }
        done((!kept.is_empty()).then_some(Wav {
            rate: capture.rate,
            channels: capture.channels,
            samples: kept,
        }));
        Ok(())
    })
}

/// Plays `sound`; `done` is told once it is over, or let go of, and
/// whether it was heard.
pub fn play(sound: Arc<Wav>, done: impl FnOnce(bool) + Send + 'static) -> Running {
    run(move |stop| {
        let played: Result<()> = (|| {
            let to = Playing::new(sound.rate, sound.channels)?;
            let mut at = 0;
            while at < sound.samples.len() && !stopped(stop) {
                at += to.put(&sound.samples[at..])?;
                to.bell.wait();
            }
            while !stopped(stop) && to.waits()? > 0 {
                to.bell.wait();
            }
            Ok(())
        })();
        done(played.is_ok());
        played
    })
}

/// The microphone at the speakers, as apps hear it. `done` is told when it
/// ends by itself: the microphone or the speakers went.
pub fn monitor(guid: String, done: impl FnOnce() + Send + 'static) -> Running {
    run(move |stop| {
        let ended = pass_on(&guid, stop);
        if !stopped(stop) {
            done();
        }
        ended
    })
}

fn pass_on(guid: &str, stop: &AtomicBool) -> Result<()> {
    let from = Capture::of(guid)?;
    let to = Playing::new(from.rate, from.channels)?;
    let most = from.rate * AHEAD / 1000;
    to.put(&vec![0.0; most as usize * usize::from(from.channels)])?;
    while !stopped(stop) {
        let mut failed = None;
        let goes = from.read(|sound| {
            // Two clocks: what gathers is left out, not heard later and
            // later.
            let played = to.waits().and_then(|w| match w > 3 * most {
                true => Ok(0),
                false => to.put(sound),
            });
            failed = played.err();
        });
        if let Some(e) = failed {
            return Err(e);
        }
        if !goes {
            break;
        }
    }
    Ok(())
}
