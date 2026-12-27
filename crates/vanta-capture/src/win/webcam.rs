//! The webcam, for its picture in a corner of a recording (`05` C6). It is
//! open, and its light on, only while there is one of these.

use super::encoder::manager;
use super::{fail, Bell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::{Interface, Result, GUID, PWSTR};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11VideoDevice};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED};

/// Its picture as it came, and how it lies in memory where it does.
pub struct Picture {
    pub sample: IMFSample,
    pub size: (u32, u32),
    pub pitch: isize,
}

// SAFETY: Media Foundation's samples may be used from any thread.
unsafe impl Send for Picture {}

#[derive(Default)]
struct Shared {
    latest: Mutex<Option<Picture>>,
    /// Why there is none.
    failed: Mutex<Option<String>>,
    over: AtomicBool,
    /// A first one came.
    came: AtomicBool,
    /// What is open, for who lets go of it: its own thread may wait for a
    /// picture that never comes.
    source: Mutex<Option<Source>>,
}

struct Source(IMFMediaSource);

// SAFETY: a media source may be used from any thread.
unsafe impl Send for Source {}

pub struct Webcam {
    shared: Arc<Shared>,
}

/// Which it is.
pub enum Which {
    /// By Windows' name for it; empty: the first there is.
    Link(String),
    /// A video in its place, over and over: what the tests see.
    #[cfg(test)]
    File(std::path::PathBuf),
}

impl Drop for Webcam {
    fn drop(&mut self) {
        // Its thread sees it at the next picture and lets the webcam go. One
        // that gives none any more would stay on: it is ended from here,
        // which wakes the thread. A driver may take its time for that.
        self.shared.over.store(true, Ordering::Release);
        if let Some(source) = lock(&self.shared.source).take() {
            std::thread::spawn(move || {
                // The whole of it: only that may go to another thread.
                let whole = source;
                let Source(source) = whole;
                // SAFETY: this thread's own; a live source.
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                    let _ = source.Shutdown();
                }
            });
        }
    }
}

impl Webcam {
    /// Opens it on a thread of its own, which takes a second; `bell` rings
    /// for each picture, and when there will be none.
    pub fn open(which: Which, device: &ID3D11Device, bell: &Arc<Bell>) -> Self {
        let shared = Arc::new(Shared::default());
        let (own, bell, device) = (Arc::clone(&shared), Arc::clone(bell), device.clone());
        std::thread::spawn(move || {
            // SAFETY: this thread's own; it ends with it.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            let since = Instant::now();
            let mut done = watch(&which, &device, &own, &bell);
            // The recording before this one may not have let go of it yet.
            // An error of ours says that there is none.
            while done.as_ref().is_err_and(|e| e.code() != E_FAIL)
                && !own.came.load(Ordering::Acquire)
                && !own.over.load(Ordering::Acquire)
                && since.elapsed() < BUSY
            {
                std::thread::sleep(Duration::from_millis(100));
                done = watch(&which, &device, &own, &bell);
            }
            if let Err(e) = done {
                *lock(&own.latest) = None;
                *lock(&own.failed) = Some(e.to_string());
                bell.ring();
            }
        });
        Self { shared }
    }

    /// The newest picture, if one came since the last time.
    pub fn take(&self) -> Option<Picture> {
        lock(&self.shared.latest).take()
    }

    pub fn has_new(&self) -> bool {
        lock(&self.shared.latest).is_some()
    }

    /// Why no more come; told once.
    pub fn failed(&self) -> Option<String> {
        lock(&self.shared.failed).take()
    }
}

fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long a webcam that something still has is asked for again.
const BUSY: Duration = Duration::from_secs(2);

/// Ends the source with the reader, whatever happens: the light goes out.
struct Open<'a>(Option<IMFMediaSource>, &'a Shared);

impl Drop for Open<'_> {
    fn drop(&mut self) {
        *lock(&self.1.source) = None;
        if let Some(source) = &self.0 {
            // SAFETY: a live source.
            let _ = unsafe { source.Shutdown() };
        }
    }
}

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

fn watch(which: &Which, device: &ID3D11Device, shared: &Shared, bell: &Bell) -> Result<()> {
    // SAFETY: Media Foundation objects made and used here.
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes = attributes.ok_or_else(|| fail("no attributes"))?;
        // Windows' own renderer has nothing for videos: by the processor.
        if device.cast::<ID3D11VideoDevice>().is_ok() {
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager(device)?)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        let (_open, reader) = match which {
            Which::Link(link) => {
                let source = Open(Some(found(link)?), shared);
                *lock(&shared.source) = source.0.clone().map(Source);
                // Let go of meanwhile: nobody else ends it.
                if shared.over.load(Ordering::Acquire) {
                    return Ok(());
                }
                let own = source.0.as_ref();
                let reader = MFCreateSourceReaderFromMediaSource(own, &attributes)?;
                (source, reader)
            }
            #[cfg(test)]
            Which::File(path) => {
                let url = windows::core::HSTRING::from(path.as_os_str());
                (
                    Open(None, shared),
                    MFCreateSourceReaderFromURL(&url, &attributes)?,
                )
            }
        };
        let size = settle(&reader)?;
        let kind = reader.GetCurrentMediaType(VIDEO)?;
        // From the bottom up where it is less than zero.
        let pitch = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|v| v as i32);
        let pitch = pitch.unwrap_or(size.0 as i32 * 4) as isize;
        while !shared.over.load(Ordering::Acquire) {
            let (mut flags, mut sample) = (0, None);
            reader.ReadSample(VIDEO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if let Some(sample) = sample {
                shared.came.store(true, Ordering::Release);
                *lock(&shared.latest) = Some(Picture {
                    sample,
                    size,
                    pitch,
                });
                bell.ring();
                #[cfg(test)]
                if matches!(which, Which::File(_)) {
                    std::thread::sleep(std::time::Duration::from_millis(33));
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                #[cfg(test)]
                if matches!(which, Which::File(_)) {
                    let start =
                        windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(0i64);
                    reader.SetCurrentPosition(&GUID::zeroed(), &start)?;
                    continue;
                }
                return Err(fail("the webcam is gone"));
            }
        }
    }
    Ok(())
}

/// How good a kind of picture is for a corner of a video: enough lines, no
/// more than the largest it is shown at needs, thirty a second.
fn worth(size: (u32, u32), fps: u32) -> (bool, bool, i64) {
    let (w, h) = size;
    let lines = i64::from(h.min(720)) - i64::from(h.saturating_sub(720));
    // One as wide as a film rather than an old screen's shape.
    (
        fps >= 24,
        w * 3 > h * 4,
        lines * 100 - i64::from(fps.abs_diff(30)),
    )
}

/// Has it give what suits best, as ordinary pictures: their size.
fn settle(reader: &IMFSourceReader) -> Result<(u32, u32)> {
    let two = |v: u64| ((v >> 32) as u32, v as u32);
    // SAFETY: a live reader and its media types.
    unsafe {
        let mut best: Option<(_, IMFMediaType, _, _)> = None;
        for i in 0.. {
            let Ok(kind) = reader.GetNativeMediaType(VIDEO, i) else {
                break;
            };
            let Ok(size) = kind.GetUINT64(&MF_MT_FRAME_SIZE).map(two) else {
                continue;
            };
            let (n, d) = kind.GetUINT64(&MF_MT_FRAME_RATE).map_or((30, 1), two);
            let fps = n / d.max(1);
            let worth = worth(size, fps);
            if best.as_ref().is_none_or(|(w, ..)| *w < worth) {
                best = Some((worth, kind, size, (n, d)));
            }
        }
        let (_, kind, size, rate) = best.ok_or_else(|| fail("the webcam has no picture"))?;
        reader.SetCurrentMediaType(VIDEO, None, &kind)?;
        let plain = MFCreateMediaType()?;
        plain.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        plain.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
        let one = |(a, b): (u32, u32)| u64::from(a) << 32 | u64::from(b);
        plain.SetUINT64(&MF_MT_FRAME_SIZE, one(size))?;
        plain.SetUINT64(&MF_MT_FRAME_RATE, one(rate))?;
        reader.SetCurrentMediaType(VIDEO, None, &plain)?;
        Ok(size)
    }
}

/// The webcams there are now: Windows' name for each, and what it is called.
/// The thread has COM and Media Foundation ready.
pub fn list() -> Vec<(String, String)> {
    let all = devices().unwrap_or_default();
    all.iter()
        .filter_map(|d| {
            let link = text(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK)?;
            Some((link, text(d, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME)?))
        })
        .collect()
}

fn found(link: &str) -> Result<IMFMediaSource> {
    let all = devices()?;
    let is = |d: &&IMFActivate| {
        let own = text(d, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
        link.is_empty() || own.is_some_and(|own| own.eq_ignore_ascii_case(link))
    };
    let one = all.iter().find(is);
    // SAFETY: a live device.
    unsafe {
        one.ok_or_else(|| fail("there is no such webcam"))?
            .ActivateObject()
    }
}

fn devices() -> Result<Vec<IMFActivate>> {
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: Media Foundation's list is taken over whole and its memory
    // given back.
    unsafe {
        let mut attributes = None;
        MFCreateAttributes(&mut attributes, 1)?;
        let attributes = attributes.ok_or_else(|| fail("no attributes"))?;
        attributes.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        MFEnumDeviceSources(&attributes, &mut list, &mut count)?;
        if list.is_null() {
            return Ok(Vec::new());
        }
        let found = (0..count as usize)
            .filter_map(|i| std::ptr::read(list.add(i)))
            .collect();
        CoTaskMemFree(Some(list.cast()));
        Ok(found)
    }
}

fn text(device: &IMFActivate, key: &GUID) -> Option<String> {
    let (mut own, mut long) = (PWSTR::null(), 0);
    // SAFETY: Windows' string, copied and given back.
    unsafe {
        device
            .cast::<IMFAttributes>()
            .ok()?
            .GetAllocatedString(key, &mut own, &mut long)
            .ok()?;
        let text = own.to_string().ok();
        CoTaskMemFree(Some(own.0.cast()));
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_webcam_gives_what_a_corner_needs() {
        let kinds = [
            ((640, 480), 30),
            ((1280, 720), 10),
            ((1920, 1080), 30),
            ((1280, 720), 30),
            ((1280, 720), 60),
            ((640, 360), 30),
        ];
        let best = kinds.iter().max_by_key(|(size, fps)| worth(*size, *fps));
        assert_eq!(best, Some(&((1280, 720), 30)));
        // An old one.
        let old = [((320, 240), 30), ((640, 480), 30), ((640, 480), 15)];
        let best = old.iter().max_by_key(|(size, fps)| worth(*size, *fps));
        assert_eq!(best, Some(&((640, 480), 30)));
    }
}
