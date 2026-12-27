//! The effect itself: an Audio Processing Object as Microsoft's
//! "Implementing Audio Processing Objects" describes it, one input, one
//! output, the same format on both.
//!
//! Windows calls [`IAudioProcessingObjectRT_Impl::APOProcess`] from the
//! audio engine's own thread, a hundred times a second, for every program
//! that listens to the microphone. It must never wait: it takes no memory,
//! asks Windows for nothing, and cannot fail (`06` M2). Everything it needs
//! is made in `LockForProcess`, which Windows calls before the first block.
//! Whatever is wrong with the rest, the sound goes on as it came: a
//! microphone that went silent is worse than one VANTA does not help.

use std::cell::UnsafeCell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use vanta_audio::keeper::Kind;
use vanta_audio::link::{Page, Seat, State, HERE};
use vanta_audio::seated::Seated;
use windows::core::{Interface, Ref, Result, GUID, HSTRING};
use windows::Win32::Foundation::{CloseHandle, E_OUTOFMEMORY, E_POINTER};
use windows::Win32::Media::Audio::Apo::{
    APOInitBaseStruct, APOInitSystemEffects, IAudioMediaType, IAudioProcessingObject,
    IAudioProcessingObjectConfiguration_Impl, IAudioProcessingObjectRT_Impl,
    IAudioProcessingObject_Impl, IAudioSystemEffects_Impl, APOERR_ALREADY_UNLOCKED,
    APOERR_APO_LOCKED, APOERR_FORMAT_NOT_SUPPORTED, APOERR_NUM_CONNECTIONS_INVALID,
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_FLAG,
    APO_FLAG_BITSPERSAMPLE_MUST_MATCH, APO_FLAG_FRAMESPERSECOND_MUST_MATCH, APO_FLAG_INPLACE,
    APO_FLAG_SAMPLESPERFRAME_MUST_MATCH, APO_REG_PROPERTIES, BUFFER_INVALID, BUFFER_SILENT,
    BUFFER_VALID, UNCOMPRESSEDAUDIOFORMAT,
};
use windows::Win32::Media::Audio::PKEY_AudioEndpoint_GUID;
use windows::Win32::System::Com::CoTaskMemAlloc;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenEventW, SetEvent, EVENT_MODIFY_STATE,
};

use crate::aside::Aside;
use crate::models;
use crate::object::Object;
use crate::off;
use crate::section::Section;
use crate::small::Small;
use crate::{Counted, EFFECT};

/// Samples as 32-bit floats, 1.0 the loudest: what the audio engine works
/// in, and the only kind VANTA processes.
const FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// The name Windows shows for the effect.
const NAME: &str = "VANTA microphone";
const RIGHTS: &str = "VANTA";

/// What the registry says of the effect too (`apps/vanta/src/microphone`).
pub const FLAGS: APO_FLAG = APO_FLAG(
    APO_FLAG_INPLACE.0
        | APO_FLAG_SAMPLESPERFRAME_MUST_MATCH.0
        | APO_FLAG_FRAMESPERSECOND_MUST_MATCH.0
        | APO_FLAG_BITSPERSAMPLE_MUST_MATCH.0,
);

pub struct Effect {
    _counted: Counted,
    /// The microphone's name in Windows, once Windows said it.
    guid: Mutex<Option<String>>,
    locked: AtomicBool,
    /// Written by `LockForProcess` and `UnlockForProcess` only, which
    /// Windows never calls while a block is being handled; read by
    /// `APOProcess`.
    ready: UnsafeCell<Option<Ready>>,
}

/// What a block of sound is handled with.
struct Ready {
    /// The bytes of one frame: a sample for every channel.
    frame: usize,
    rate: f32,
    /// The most frames in a block.
    most: u32,
    channels: u32,
    /// What is done to the sound; none for a kind VANTA does not process,
    /// or without a page.
    seated: Option<Box<Seated>>,
    /// It panicked once: the sound goes on without it from then on. A panic
    /// that got out would end Windows' audio engine, and every sound.
    failed: bool,
    /// The switch is on: nothing of the below is run ([`crate::off`]).
    off: Arc<AtomicBool>,
    /// The thread that belongs to it, let go of first.
    aside: Option<Aside>,
    /// Its place on the page; valid while `section` is.
    seat: Option<NonNull<Seat>>,
    section: Option<Section>,
    /// The ticks of a second.
    ticks: f32,
}

// SAFETY: see `ready`: Windows keeps the calls that write it and the one
// that reads it apart; the rest is atomics and a lock.
unsafe impl Send for Effect {}
// SAFETY: as above.
unsafe impl Sync for Effect {}

impl Effect {
    pub fn new() -> Effect {
        Effect {
            _counted: Counted::new(),
            guid: Mutex::new(None),
            locked: AtomicBool::new(false),
            ready: UnsafeCell::new(None),
        }
    }
}

/// The sound's format, when it is one of plain samples.
fn format(kind: &IAudioMediaType) -> Option<UNCOMPRESSEDAUDIOFORMAT> {
    let mut f = UNCOMPRESSEDAUDIOFORMAT::default();
    // SAFETY: Windows writes into `f`.
    unsafe { kind.GetUncompressedAudioFormat(&mut f) }.ok()?;
    (f.dwSamplesPerFrame > 0 && f.dwBytesPerSampleContainer > 0).then_some(f)
}

fn same(a: &UNCOMPRESSEDAUDIOFORMAT, b: &UNCOMPRESSEDAUDIOFORMAT) -> bool {
    a.guidFormatType == b.guidFormatType
        && a.dwSamplesPerFrame == b.dwSamplesPerFrame
        && a.dwBytesPerSampleContainer == b.dwBytesPerSampleContainer
        && a.dwValidBitsPerSample == b.dwValidBitsPerSample
        && a.fFramesPerSecond == b.fFramesPerSecond
}

/// Whether VANTA processes sound of this format (`06` M2); any other goes
/// on as it came.
fn processed(f: &UNCOMPRESSEDAUDIOFORMAT) -> bool {
    f.guidFormatType == FLOAT
        && f.dwBytesPerSampleContainer == 4
        && matches!(f.dwSamplesPerFrame, 1 | 2)
        && [44_100.0, 48_000.0, 96_000.0].contains(&f.fFramesPerSecond)
}

/// The answer for either side's format: any plain one, as long as both
/// sides have the same.
fn agree(
    opposite: &Ref<IAudioMediaType>,
    requested: &Ref<IAudioMediaType>,
) -> Result<IAudioMediaType> {
    let requested = requested.ok()?;
    let f = format(requested).ok_or(APOERR_FORMAT_NOT_SUPPORTED)?;
    if let Some(opposite) = opposite.as_ref() {
        let o = format(opposite).ok_or(APOERR_FORMAT_NOT_SUPPORTED)?;
        if !same(&o, &f) {
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        }
    }
    Ok(requested.clone())
}

fn text(s: &str) -> [u16; 256] {
    let mut out = [0u16; 256];
    for (to, from) in out[..255].iter_mut().zip(s.encode_utf16()) {
        *to = from;
    }
    out
}

impl IAudioProcessingObject_Impl for Object<Effect> {
    fn Reset(&self) -> Result<()> {
        Ok(())
    }

    /// How late the sound is, in units of 100 ns.
    fn GetLatency(&self) -> Result<i64> {
        // SAFETY: not called while it is locked or unlocked.
        let ready = unsafe { &*self.ready.get() };
        let late = ready.as_ref().and_then(|r| {
            let frames = r.seated.as_ref()?.delay() as f64;
            Some((frames * 1e7 / f64::from(r.rate)).round() as i64)
        });
        Ok(late.unwrap_or(0))
    }

    fn GetRegistrationProperties(&self) -> Result<*mut APO_REG_PROPERTIES> {
        // SAFETY: memory of that size from COM's allocator, which the caller
        // gives back; written whole.
        unsafe {
            let p = CoTaskMemAlloc(size_of::<APO_REG_PROPERTIES>()).cast::<APO_REG_PROPERTIES>();
            if p.is_null() {
                return Err(E_OUTOFMEMORY.into());
            }
            p.write(APO_REG_PROPERTIES {
                clsid: EFFECT,
                Flags: FLAGS,
                szFriendlyName: text(NAME),
                szCopyrightInfo: text(RIGHTS),
                u32MajorVersion: 1,
                u32MinorVersion: 0,
                u32MinInputConnections: 1,
                u32MaxInputConnections: 1,
                u32MinOutputConnections: 1,
                u32MaxOutputConnections: 1,
                u32MaxInstances: u32::MAX,
                u32NumAPOInterfaces: 1,
                iidAPOInterfaceList: [IAudioProcessingObject::IID],
            });
            Ok(p)
        }
    }

    /// `data` begins with [`APOInitSystemEffects`]; Windows 8.1's and 11's
    /// longer kinds begin with the same fields.
    fn Initialize(&self, size: u32, data: *const u8) -> Result<()> {
        if data.is_null() || (size as usize) < size_of::<APOInitSystemEffects>() {
            // Nothing said of the microphone: the sound goes on all the
            // same.
            return Ok(());
        }
        // SAFETY: at least that long; Windows aligns what it hands over.
        let begun = unsafe { &*data.cast::<APOInitBaseStruct>() };
        if (begun.cbSize as usize) < size_of::<APOInitSystemEffects>() {
            return Ok(());
        }
        // SAFETY: as above. The stores in it stay the caller's.
        let begun = unsafe { &*data.cast::<APOInitSystemEffects>() };
        let guid = begun.pAPOEndpointProperties.as_ref().and_then(|store| {
            // SAFETY: a store of the caller's, alive for this call.
            unsafe { store.GetValue(&PKEY_AudioEndpoint_GUID) }
                .ok()
                .map(|v| v.to_string())
        });
        *self.guid.lock().unwrap_or_else(PoisonError::into_inner) =
            guid.filter(|g| g.starts_with('{'));
        Ok(())
    }

    fn IsInputFormatSupported(
        &self,
        opposite: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        agree(&opposite, &requested)
    }

    fn IsOutputFormatSupported(
        &self,
        opposite: Ref<IAudioMediaType>,
        requested: Ref<IAudioMediaType>,
    ) -> Result<IAudioMediaType> {
        agree(&opposite, &requested)
    }

    fn GetInputChannelCount(&self) -> Result<u32> {
        // SAFETY: not called while it is locked or unlocked.
        let ready = unsafe { &*self.ready.get() };
        Ok(ready.as_ref().map_or(0, |r| r.channels))
    }
}

impl IAudioProcessingObjectConfiguration_Impl for Object<Effect> {
    fn LockForProcess(
        &self,
        inputs: u32,
        input: *const *const APO_CONNECTION_DESCRIPTOR,
        outputs: u32,
        output: *const *const APO_CONNECTION_DESCRIPTOR,
    ) -> Result<()> {
        if inputs != 1 || outputs != 1 {
            return Err(APOERR_NUM_CONNECTIONS_INVALID.into());
        }
        if input.is_null() || output.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: one of each, as Windows said.
        let (from, to) = unsafe {
            let from = (*input).as_ref().ok_or(E_POINTER)?;
            let to = (*output).as_ref().ok_or(E_POINTER)?;
            (from, to)
        };
        let kind = |d: &APO_CONNECTION_DESCRIPTOR| d.pFormat.as_ref().and_then(format);
        let f = kind(from).ok_or(APOERR_FORMAT_NOT_SUPPORTED)?;
        let g = kind(to).ok_or(APOERR_FORMAT_NOT_SUPPORTED)?;
        if !same(&f, &g) {
            return Err(APOERR_FORMAT_NOT_SUPPORTED.into());
        }
        if self.locked.swap(true, Ordering::AcqRel) {
            return Err(APOERR_APO_LOCKED.into());
        }
        let section = self
            .guid
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_deref()
            .and_then(|guid| Section::open(guid).ok());
        let seat = section.as_ref().and_then(|s| {
            // SAFETY: no arguments.
            let engine = unsafe { GetCurrentProcessId() };
            s.page()
                .sit(engine, f.fFramesPerSecond as u32, f.dwSamplesPerFrame)
                .map(NonNull::from)
        });
        let off = Arc::new(AtomicBool::new(off::is_set()));
        let runs = processed(&f) && !off.load(Ordering::Relaxed);
        let make = || {
            // SAFETY: the page outlives this call.
            let seat = seat.map(|s| unsafe { s.as_ref() });
            let kind = Kind {
                rate: f.fFramesPerSecond as usize,
                channels: f.dwSamplesPerFrame as usize,
                block: from.u32MaxFrameCount.min(to.u32MaxFrameCount) as usize,
            };
            Box::new(Seated::new(kind, seat))
        };
        let seated = (runs && seat.is_some())
            .then(|| catch_unwind(AssertUnwindSafe(make)).ok())
            .flatten();
        // Without its thread the sound has the engine without a model.
        let keeper = seated.as_ref().map(|s| s.keeper(models::make));
        let aside = keeper.and_then(|k| Aside::new(k, Arc::clone(&off)).ok());
        here();
        let mut ticks = 0;
        // SAFETY: Windows writes into `ticks`.
        let _ = unsafe { QueryPerformanceFrequency(&mut ticks) };
        // SAFETY: Windows sends no block before this returns.
        unsafe {
            *self.ready.get() = Some(Ready {
                frame: f.dwSamplesPerFrame as usize * f.dwBytesPerSampleContainer as usize,
                most: from.u32MaxFrameCount.min(to.u32MaxFrameCount),
                rate: f.fFramesPerSecond,
                channels: f.dwSamplesPerFrame,
                seated,
                failed: false,
                off,
                aside,
                seat,
                section,
                ticks: ticks as f32,
            });
        }
        Ok(())
    }

    fn UnlockForProcess(&self) -> Result<()> {
        if !self.locked.swap(false, Ordering::AcqRel) {
            return Err(APOERR_ALREADY_UNLOCKED.into());
        }
        // SAFETY: Windows sends no block after the last one returned.
        drop(unsafe { (*self.ready.get()).take() });
        Ok(())
    }
}

/// Tells the app that a microphone's sound comes: it sends the settings.
/// Without the app there is nobody to tell.
fn here() {
    // SAFETY: the handle is closed once, after its only use.
    unsafe {
        if let Ok(event) = OpenEventW(EVENT_MODIFY_STATE, false, &HSTRING::from(HERE)) {
            let _ = SetEvent(event);
            let _ = CloseHandle(event);
        }
    }
}

fn now() -> i64 {
    let mut ticks = 0;
    // SAFETY: Windows writes into `ticks`; it reads the processor's counter
    // and asks nobody.
    let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
    ticks
}

impl Ready {
    /// A block where it is to come out: `sound` holds what came in.
    fn block(&mut self, page: &Page, seat: &Seat, sound: &mut [f32]) {
        if self.failed || self.off.load(Ordering::Relaxed) {
            seat.beat(State::Raw);
            return;
        }
        let state = match &mut self.seated {
            Some(seated) => {
                let begun = now();
                let _small = Small::flushed();
                let work = AssertUnwindSafe(|| {
                    #[cfg(test)]
                    fails::now();
                    seated.block(page, seat, sound)
                });
                let Ok(state) = catch_unwind(work) else {
                    self.failed = true;
                    seat.beat(State::Raw);
                    return;
                };
                let whole = (sound.len() / self.channels as usize) as f32 / self.rate;
                let took = (now() - begun) as f32 / self.ticks.max(1.0);
                let aside = seated.aside().as_secs_f32();
                let whole = whole.max(1e-6);
                seat.took(took / whole, aside / whole);
                state
            }
            None => State::Format,
        };
        seat.beat(state);
    }
}

impl Drop for Ready {
    fn drop(&mut self) {
        drop(self.aside.take());
        if let Some(seat) = self.seat {
            // SAFETY: the section is dropped after this.
            unsafe { seat.as_ref() }.leave();
        }
    }
}

impl IAudioProcessingObjectRT_Impl for Object<Effect> {
    /// The audio engine's own thread: see the top of this file.
    fn APOProcess(
        &self,
        inputs: u32,
        input: *const *const APO_CONNECTION_PROPERTY,
        outputs: u32,
        output: *mut *mut APO_CONNECTION_PROPERTY,
    ) {
        if inputs == 0 || outputs == 0 || input.is_null() || output.is_null() {
            return;
        }
        // SAFETY: Windows' own pointers, looked at before they are followed;
        // the buffers hold the frames said in `LockForProcess`. `ready` is
        // not written while a block is handled.
        unsafe {
            let (Some(from), Some(to)) = ((*input).as_ref(), (*output).as_mut()) else {
                return;
            };
            let Some(ready) = (*self.ready.get()).as_mut() else {
                return;
            };
            let frames = from.u32ValidFrameCount.min(ready.most);
            let bytes = frames as usize * ready.frame;
            to.u32ValidFrameCount = frames;
            to.u32BufferFlags = from.u32BufferFlags;
            if from.u32BufferFlags == BUFFER_INVALID || from.pBuffer == 0 || to.pBuffer == 0 {
                return;
            }
            let silent = from.u32BufferFlags == BUFFER_SILENT;
            if silent && ready.seated.is_some() {
                // What is in the block is not said to be zeroes; what comes
                // out may still be the last of a word.
                std::ptr::write_bytes(to.pBuffer as *mut u8, 0, bytes);
                to.u32BufferFlags = BUFFER_VALID;
            } else if from.pBuffer != to.pBuffer {
                std::ptr::copy(from.pBuffer as *const u8, to.pBuffer as *mut u8, bytes);
            }
            let Some(seat) = ready.seat else {
                return;
            };
            let Some(page) = ready.section.as_ref().map(|s| NonNull::from(s.page())) else {
                return;
            };
            // Samples are floats and lie as floats do; another kind is
            // handed on, and its bytes are not looked at.
            let floats = ready.seated.is_some() && to.pBuffer % align_of::<f32>() == 0;
            let sound = if floats {
                std::slice::from_raw_parts_mut(to.pBuffer as *mut f32, bytes / size_of::<f32>())
            } else {
                &mut []
            };
            ready.block(page.as_ref(), seat.as_ref(), sound);
        }
    }

    fn CalcInputFrames(&self, frames: u32) -> u32 {
        frames
    }

    fn CalcOutputFrames(&self, frames: u32) -> u32 {
        frames
    }
}

impl IAudioSystemEffects_Impl for Object<Effect> {}

/// A panic where a test wants one.
#[cfg(test)]
pub mod fails {
    thread_local! {
        pub static NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    pub fn now() {
        assert!(!NEXT.take(), "a test wanted it");
    }
}
