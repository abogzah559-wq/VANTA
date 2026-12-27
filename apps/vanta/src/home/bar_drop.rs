//! Files dragged onto the VANTA bar from another program (`04` S1.3): the
//! OLE drop target of each bar's window. The decisions live in
//! [`super::bar_apps`]; this only adapts the COM interface. A port of
//! Muelle 0.1.34's `apps/dock/src/drop.rs` (MIT), each target told which
//! bar it serves.
//!
//! `#![allow(unsafe_code)]`: OLE's calls and the dropped files' list.
#![allow(unsafe_code)]

use std::cell::Cell;
use std::path::PathBuf;

use windows::core::{implement, Ref, Result};
use windows::Win32::Foundation::{HWND, POINTL};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

use super::bar_apps::{self, Dropped};

thread_local! {
    /// Bars taking drops on this thread: OLE is on while there are any.
    static TAKING: Cell<usize> = const { Cell::new(0) };
}

/// The bar in the window `hwnd` takes dropped files.
pub fn accept(hwnd: HWND) {
    if TAKING.get() == 0 {
        // SAFETY: Paired with `OleUninitialize` when the last bar goes; the
        // thread is single-threaded already (the UI's).
        if let Err(e) = unsafe { OleInitialize(None) } {
            crate::log::error("bar", &e);
            return;
        }
    }
    let target: IDropTarget = DropTarget {
        bar: hwnd.0 as isize,
    }
    .into();
    // SAFETY: Our own window; OLE holds the target until `refuse`.
    match unsafe { RegisterDragDrop(hwnd, &target) } {
        Ok(()) => TAKING.set(TAKING.get() + 1),
        Err(e) => {
            crate::log::error("bar", &e);
            if TAKING.get() == 0 {
                // SAFETY: Pairs the `OleInitialize` above.
                unsafe { OleUninitialize() };
            }
        }
    }
}

/// The bar in `hwnd` takes no more drops: before its window goes.
pub fn refuse(hwnd: HWND) {
    // SAFETY: Our own window, registered in `accept`.
    if unsafe { RevokeDragDrop(hwnd) }.is_ok() {
        TAKING.set(TAKING.get().saturating_sub(1));
        if TAKING.get() == 0 {
            // SAFETY: Pairs the `OleInitialize` of the first bar.
            unsafe { OleUninitialize() };
        }
    }
}

/// The drop target of the bar in the window `bar` (tests: a drag from
/// Explorer, without the mouse).
pub fn target(bar: HWND) -> IDropTarget {
    DropTarget {
        bar: bar.0 as isize,
    }
    .into()
}

#[implement(IDropTarget)]
struct DropTarget {
    bar: isize,
}

/// Writes the chosen effect, limited to those the drag source allows.
fn answer(effect: *mut DROPEFFECT, chosen: Dropped) {
    if effect.is_null() {
        return;
    }
    let chosen = match chosen {
        Dropped::Pin => DROPEFFECT_LINK,
        Dropped::Nothing => DROPEFFECT_NONE,
    };
    // SAFETY: OLE passes a valid pointer holding the allowed effects.
    unsafe { *effect = DROPEFFECT((*effect).0 & chosen.0) };
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // A hidden bar comes out for what is carried to it.
        super::bar::carried_over(self.bar, true);
        let files = data.ok().map(dropped_files).unwrap_or_default();
        answer(
            effect,
            bar_apps::drag_enter(self.bar, &files, (point.x, point.y)),
        );
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        answer(effect, bar_apps::drag_over(self.bar, (point.x, point.y)));
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        bar_apps::drag_leave();
        super::bar::carried_over(self.bar, false);
        Ok(())
    }

    fn Drop(
        &self,
        _data: Ref<IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        answer(effect, bar_apps::drop_files(self.bar, (point.x, point.y)));
        super::bar::carried_over(self.bar, false);
        Ok(())
    }
}

fn dropped_files(data: &IDataObject) -> Vec<PathBuf> {
    let format = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: The medium is released after reading; each buffer is sized from
    // the length DragQueryFileW reports.
    unsafe {
        let Ok(mut medium) = data.GetData(&format) else {
            return Vec::new();
        };
        let drop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        let files = (0..count)
            .map(|index| {
                let len = DragQueryFileW(drop, index, None) as usize;
                let mut buffer = vec![0u16; len + 1];
                DragQueryFileW(drop, index, Some(&mut buffer));
                PathBuf::from(String::from_utf16_lossy(&buffer[..len]))
            })
            .collect();
        ReleaseStgMedium(&mut medium);
        files
    }
}
