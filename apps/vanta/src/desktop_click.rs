//! A double click on an empty spot of the desktop hides its icons, and
//! another one brings them back (while VANTA runs). The icons are hidden
//! the way the desktop's own menu does it ("Show desktop icons"), so they
//! stay as left when VANTA quits, and "Icons on the desktop" in Aesthetics
//! shows the same thing.

/// What is under a double click on the desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
    /// An icon: Windows opens it, VANTA does nothing.
    Icon,
    /// The desktop itself, with its icons showing or hidden.
    Empty,
}

/// Accessibility's name for what is under the pointer, as a number: only
/// an item of the icons' list is an icon.
pub fn under(role: Option<i32>) -> Under {
    const LIST_ITEM: i32 = 0x22;
    if role == Some(LIST_ITEM) {
        Under::Icon
    } else {
        Under::Empty
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    use super::{under, Under};
    use std::sync::mpsc::{channel, Sender};
    use std::sync::Mutex;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{AccessibleObjectFromPoint, IAccessible};

    fn role_at(pt: POINT) -> Option<i32> {
        let mut acc: Option<IAccessible> = None;
        let mut child = VARIANT::default();
        // SAFETY: both places are live for the call; the object is
        // released when dropped.
        unsafe {
            AccessibleObjectFromPoint(pt, &mut acc, &mut child).ok()?;
            let role = acc?.get_accRole(&child).ok()?;
            i32::try_from(&role).ok()
        }
    }

    static CLICKS: Mutex<Option<Sender<(i32, i32)>>> = Mutex::new(None);

    pub fn double_click(x: i32, y: i32) {
        let mut slot = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            let (tx, rx) = channel::<(i32, i32)>();
            let made = std::thread::Builder::new()
                .name("desktop-click".into())
                .spawn(move || {
                    // SAFETY: COM for this thread, for its whole life.
                    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                    for (x, y) in rx {
                        if under(role_at(POINT { x, y })) == Under::Empty {
                            crate::aesthetics::toggle_desktop_icons();
                            crate::home::clean_desktop::icons_changed();
                        }
                    }
                });
            if made.is_err() {
                return;
            }
            *slot = Some(tx);
        }
        if let Some(tx) = slot.as_ref() {
            let _ = tx.send((x, y));
        }
    }
}

/// A double click on the desktop at this point (from the mouse hook, which
/// lets it through): answered on another thread.
pub fn double_click(x: i32, y: i32) {
    #[cfg(windows)]
    win::double_click(x, y);
    #[cfg(not(windows))]
    let _ = (x, y);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_icon_is_left_to_windows() {
        assert_eq!(under(Some(0x22)), Under::Icon);
        // The list itself, a plain window, or nothing readable.
        assert_eq!(under(Some(0x21)), Under::Empty);
        assert_eq!(under(Some(0x0A)), Under::Empty);
        assert_eq!(under(None), Under::Empty);
    }
}
