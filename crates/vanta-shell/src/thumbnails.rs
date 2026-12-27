//! Live thumbnails of windows, composed by DWM into one of VANTA's windows
//! (the same mechanism as the taskbar's previews). They cost DWM work, not
//! VANTA's memory. Ported from Muelle 0.1.34 (`apps/dock/src/thumbnails.rs`,
//! MIT); the dock's badge corner (`place`) is left out: the bar has none.
//!
//! `#![allow(unsafe_code)]`: DWM's thumbnail calls have no safe wrapper.
#![allow(unsafe_code)]

use std::collections::HashMap;

use windows::Win32::{
    Foundation::{HWND, RECT, SIZE},
    Graphics::Dwm::{
        DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
        DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
        DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    },
};

struct Thumbnail {
    handle: isize,
    source: SIZE,
    /// Last destination applied, to skip redundant DWM calls.
    placed: Option<(RECT, u8)>,
}

impl Drop for Thumbnail {
    fn drop(&mut self) {
        // SAFETY: `handle` came from DwmRegisterThumbnail and is released once.
        unsafe {
            let _ = DwmUnregisterThumbnail(self.handle);
        }
    }
}

/// The thumbnails shown in one window, by the windows they show.
pub struct Thumbnails {
    destination: HWND,
    live: HashMap<isize, Thumbnail>,
}

impl Thumbnails {
    /// None yet, for `destination` (a top-level window of VANTA's).
    pub fn new(destination: HWND) -> Self {
        Self {
            destination,
            live: HashMap::new(),
        }
    }

    /// Keeps one thumbnail per window in `windows`, releasing the others.
    pub fn sync(&mut self, windows: &[isize]) {
        self.live.retain(|hwnd, _| windows.contains(hwnd));
        for &hwnd in windows {
            if let Some(thumbnail) = self.live.get_mut(&hwnd) {
                // Revalidate on window events, never on the animation path.
                // SAFETY: the handle is live while it is kept.
                if let Ok(source) = unsafe { DwmQueryThumbnailSourceSize(thumbnail.handle) } {
                    thumbnail.source = source;
                }
                continue;
            }
            // SAFETY: Both windows exist; a source that just closed makes the call fail.
            let registered =
                unsafe { DwmRegisterThumbnail(self.destination, HWND(hwnd as *mut _)) };
            if let Ok(handle) = registered {
                self.live.insert(
                    hwnd,
                    Thumbnail {
                        handle,
                        // SAFETY: The thumbnail was registered just above.
                        source: unsafe { DwmQueryThumbnailSourceSize(handle) }.unwrap_or_default(),
                        placed: None,
                    },
                );
            }
        }
    }

    /// The size of `hwnd`'s window as DWM shows it, pixels (none: it has
    /// no thumbnail here).
    pub fn source(&self, hwnd: isize) -> Option<(i32, i32)> {
        self.live.get(&hwnd).map(|t| (t.source.cx, t.source.cy))
    }

    /// Fits the preview with its bottom edge on the caption's common
    /// baseline (`slot`'s bottom), in the middle across: client pixels of
    /// the destination. `opacity` 0 hides it. The bounds DWM was given, so
    /// that what is drawn round the image can follow it.
    pub fn place_preview(&mut self, hwnd: isize, slot: RECT, opacity: u8) -> Option<RECT> {
        let thumbnail = self.live.get_mut(&hwnd)?;
        let width = (slot.right - slot.left) as f32;
        let (w, h) = thumbnail.fit(width, (slot.bottom - slot.top) as f32);
        let w = w.round().max(1.0) as i32;
        let h = h.round().max(1.0) as i32;
        let left = slot.left + ((slot.right - slot.left) - w) / 2;
        let destination = RECT {
            left,
            top: slot.bottom - h,
            right: left + w,
            bottom: slot.bottom,
        };
        thumbnail
            .update(destination, opacity)
            .then_some(destination)
    }

    /// The size `hwnd`'s preview takes in a slot `width` by `height` (none:
    /// it has no thumbnail here).
    pub fn fitted(&self, hwnd: isize, width: f32, height: f32) -> Option<(f32, f32)> {
        self.live.get(&hwnd).map(|t| t.fit(width, height))
    }

    /// Hides every thumbnail (opacity 0), where it is.
    pub fn hide(&mut self) {
        for thumbnail in self.live.values_mut() {
            if let Some((at, _)) = thumbnail.placed {
                thumbnail.update(at, 0);
            }
        }
    }

    /// Where `hwnd`'s thumbnail was last put, and its opacity.
    pub fn placed(&self, hwnd: isize) -> Option<(RECT, u8)> {
        self.live.get(&hwnd)?.placed
    }
}

impl Thumbnail {
    fn fit(&self, width: f32, height: f32) -> (f32, f32) {
        fit(self.source, width, height)
    }

    fn update(&mut self, destination: RECT, opacity: u8) -> bool {
        if self.placed == Some((destination, opacity)) {
            return true;
        }

        let properties = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: destination,
            opacity,
            fVisible: (opacity > 0).into(),
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        // SAFETY: Valid handle and properties structure.
        if unsafe { DwmUpdateThumbnailProperties(self.handle, &properties) }.is_err() {
            return false;
        }
        self.placed = Some((destination, opacity));
        true
    }
}

/// The largest size of `source`'s shape inside `width` × `height`.
fn fit(source: SIZE, width: f32, height: f32) -> (f32, f32) {
    let ratio = if source.cx > 0 && source.cy > 0 {
        source.cx as f32 / source.cy as f32
    } else {
        1.0
    };
    if ratio >= width / height {
        (width, width / ratio)
    } else {
        (height * ratio, height)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VANTA's: a wide window fills the width, a tall one the height, and a
    /// window DWM gives no size to is square.
    #[test]
    fn a_thumbnail_keeps_its_window_s_shape() {
        let size = |cx, cy| SIZE { cx, cy };
        assert_eq!(fit(size(1600, 900), 200.0, 120.0), (200.0, 112.5));
        assert_eq!(fit(size(400, 800), 200.0, 120.0), (60.0, 120.0));
        assert_eq!(fit(size(0, 0), 200.0, 120.0), (120.0, 120.0));
    }
}
