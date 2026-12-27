//! Takes the picture the game is about to show: a copy of it, by the
//! graphics card, in a texture the recorder has too.
//!
//! Everything that is needed is made with the first picture, and again when
//! the game's size changes; after that a picture is one copy and one word on
//! the page. Nothing is waited for: a picture for which there is no room is
//! not taken.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::SeqCst};
use std::sync::Mutex;

use vanta_inside::page::{Page, Want, Why};
use windows::core::Interface;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGISwapChain;
use windows::Win32::System::Performance::QueryPerformanceCounter;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GA_ROOT};

use crate::{guard, line};

mod eleven;
mod twelve;

pub use twelve::learn;

/// What the pictures of a swap chain are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Shape {
    size: (u32, u32),
    format: DXGI_FORMAT,
    samples: u32,
}

/// What copies a device's pictures.
enum Kit {
    Eleven(eleven::Kit),
    Twelve(twelve::Kit),
}

struct Made {
    shape: Shape,
    /// The swap chain it is for, to know it again: never looked into.
    chain: usize,
    kit: Kit,
}

static MADE: Mutex<Option<Made>> = Mutex::new(None);
/// Whether there is something in `MADE`.
static ANY: AtomicBool = AtomicBool::new(false);
/// The library goes: what was made goes with the next picture.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// Something went wrong: the game is left alone for good.
static BROKEN: AtomicBool = AtomicBool::new(false);
/// When the last picture was taken, and its number.
static LAST: AtomicI64 = AtomicI64::new(i64::MIN / 2);
static NUMBER: AtomicU64 = AtomicU64::new(0);

/// The performance counter.
fn ticks() -> i64 {
    let mut now = 0;
    // SAFETY: a valid out slot.
    let _ = unsafe { QueryPerformanceCounter(&raw mut now) };
    now
}

/// The game shows a picture of `chain`: it is taken, if it is wanted.
pub fn picture(chain: *mut c_void) {
    let Some(line) = line::get() else {
        return;
    };
    if BROKEN.load(SeqCst) {
        return;
    }
    let page = line.page();
    if LEAVING.load(SeqCst) {
        if ANY.load(SeqCst) && guard::run(let_go).is_none() {
            BROKEN.store(true, SeqCst);
        }
        return;
    }
    if page.want() != Want::Pictures {
        return;
    }
    let now = ticks();
    if now.saturating_sub(LAST.load(SeqCst)) < page.least.load(SeqCst) {
        return;
    }
    match guard::run(|| take(chain, page, now)) {
        Some(Ok(true)) => {
            LAST.store(now, SeqCst);
            line.ring();
        }
        Some(Ok(false)) => {}
        Some(Err(why)) => {
            BROKEN.store(true, SeqCst);
            page.refuse(why);
        }
        None => {
            BROKEN.store(true, SeqCst);
            page.refuse(Why::Fault);
        }
    }
}

/// The game changes the size of `chain`'s pictures: nothing of them may be
/// in use then.
pub fn rest(chain: *mut c_void) {
    if !ANY.load(SeqCst) || BROKEN.load(SeqCst) {
        return;
    }
    let done = guard::run(|| {
        let Ok(mut made) = MADE.lock() else {
            return;
        };
        if made.as_ref().is_some_and(|m| m.chain == chain as usize) {
            if let Some(Made {
                kit: Kit::Twelve(kit),
                ..
            }) = made.as_ref()
            {
                kit.finish(NUMBER.load(SeqCst));
            }
            *made = None;
            ANY.store(false, SeqCst);
        }
    });
    if done.is_none() {
        BROKEN.store(true, SeqCst);
    }
}

/// The library goes.
pub fn leave() {
    LEAVING.store(true, SeqCst);
}

pub fn is_empty() -> bool {
    !ANY.load(SeqCst)
}

/// Lets go of what was made.
pub fn let_go() {
    if let Ok(mut made) = MADE.try_lock() {
        if let Some(Made {
            kit: Kit::Twelve(kit),
            ..
        }) = made.as_ref()
        {
            kit.finish(NUMBER.load(SeqCst));
        }
        *made = None;
        ANY.store(false, SeqCst);
    }
}

/// Whether a swap chain's window is the one wanted, or in it.
fn is_wanted(window: HWND, page: &Page) -> bool {
    let wanted = page.window.load(SeqCst);
    let is = |h: HWND| h.0 as usize as u64 == wanted;
    // SAFETY: a query of a window; a stale one has no ancestor.
    is(window) || is(unsafe { GetAncestor(window, GA_ROOT) })
}

/// The format of the copies of pictures in `format`: the same bits, read as
/// they are. `None` for a kind that is not taken.
fn plain(format: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    match format {
        DXGI_FORMAT_R8G8B8A8_UNORM
        | DXGI_FORMAT_R8G8B8A8_UNORM_SRGB
        | DXGI_FORMAT_R8G8B8A8_TYPELESS => Some(DXGI_FORMAT_R8G8B8A8_UNORM),
        DXGI_FORMAT_B8G8R8A8_UNORM
        | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB
        | DXGI_FORMAT_B8G8R8A8_TYPELESS => Some(DXGI_FORMAT_B8G8R8A8_UNORM),
        DXGI_FORMAT_R10G10B10A2_UNORM | DXGI_FORMAT_R10G10B10A2_TYPELESS => {
            Some(DXGI_FORMAT_R10G10B10A2_UNORM)
        }
        // The light of an HDR game: the recorder takes the screen's then.
        _ => None,
    }
}

/// Takes the picture. False when it is not wanted, or there is no room.
fn take(chain: *mut c_void, page: &Page, now: i64) -> Result<bool, Why> {
    // SAFETY: the game's own swap chain, alive through the call it made.
    let of = unsafe { IDXGISwapChain::from_raw_borrowed(&chain) }.ok_or(Why::Failed)?;
    // SAFETY: a live swap chain.
    let desc = unsafe { of.GetDesc() }.map_err(|_| Why::Failed)?;
    if !is_wanted(desc.OutputWindow, page) {
        return Ok(false);
    }
    let Ok(mut made) = MADE.try_lock() else {
        return Ok(false);
    };
    let shape = Shape {
        size: (desc.BufferDesc.Width, desc.BufferDesc.Height),
        format: desc.BufferDesc.Format,
        samples: desc.SampleDesc.Count,
    };
    let fits = |m: &Made| m.shape == shape && m.chain == chain as usize;
    if !made.as_ref().is_some_and(fits) {
        *made = None;
        let kit = match eleven::Kit::new(of, &shape, page)? {
            Some(kit) => Kit::Eleven(kit),
            None => Kit::Twelve(twelve::Kit::new(of, &shape, page)?),
        };
        *made = Some(Made {
            shape,
            chain: chain as usize,
            kit,
        });
        ANY.store(true, SeqCst);
    }
    let Some(Made { kit, .. }) = made.as_ref() else {
        return Ok(false);
    };
    let (ready, done) = match kit {
        Kit::Eleven(k) => k.counts(),
        Kit::Twelve(k) => k.counts(),
    };
    let Some(slot) = page.to_draw_in(ready, done) else {
        return Ok(false);
    };
    let number = NUMBER.load(SeqCst) + 1;
    match kit {
        Kit::Eleven(k) => k.copy(of, slot, number)?,
        Kit::Twelve(k) => k.copy(of, slot, number)?,
    }
    NUMBER.store(number, SeqCst);
    page.drew(slot, number, now);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pictures_of_known_bits_are_taken() {
        assert_eq!(
            plain(DXGI_FORMAT_R8G8B8A8_UNORM_SRGB),
            Some(DXGI_FORMAT_R8G8B8A8_UNORM)
        );
        assert_eq!(
            plain(DXGI_FORMAT_B8G8R8A8_UNORM),
            Some(DXGI_FORMAT_B8G8R8A8_UNORM)
        );
        assert_eq!(plain(DXGI_FORMAT_R16G16B16A16_FLOAT), None);
        assert_eq!(plain(DXGI_FORMAT_UNKNOWN), None);
    }
}
