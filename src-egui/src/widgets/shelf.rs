//! The file shelf: files dropped on the panel wait there, and are dragged
//! out again into a folder, the desktop or any program — as a real Windows
//! file drag. The shelf holds the files' paths only; nothing is copied or
//! moved until they are dropped somewhere.
//!
//! The drag is Windows' own: the shell makes the data the files travel as
//! and OLE runs the drag on a thread of its own, which ends with the drag.
//!
//! The drag is adapted from Lucent's `win32/file_drag.rs` (MIT, ©
//! Ayoub-Yone).

use std::path::Path;

/// Adds dropped files to the shelf: none twice, only ones that exist, the
/// newest first, at most `most`.
pub fn add(shelf: &mut Vec<String>, dropped: &[String], most: usize) {
    for path in dropped {
        if path.is_empty() || !Path::new(path).exists() {
            continue;
        }
        shelf.retain(|p| !p.eq_ignore_ascii_case(path));
        shelf.insert(0, path.clone());
    }
    shelf.truncate(most);
}

/// A file's name, as its row shows it.
pub fn name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// Starts dragging the files (the mouse button is down on a row). Returns
/// at once; the drag ends when the button is let go, or with Esc.
pub fn drag(paths: Vec<String>) -> bool {
    if paths.is_empty() {
        return false;
    }
    #[cfg(windows)]
    {
        // The thread the pointer's button was pressed on: the drag reads
        // the button through it.
        let pressed_on = win::this_thread();
        std::thread::Builder::new()
            .name("file-drag".into())
            .spawn(move || win::run(&paths, pressed_on))
            .is_ok()
    }
    #[cfg(not(windows))]
    false
}

#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls, each with its reason beside it.
mod win {
    use windows::core::{implement, BOOL, HRESULT, HSTRING};
    use windows::Win32::Foundation::{
        DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, S_OK,
    };
    use windows::Win32::System::Com::IDataObject;
    use windows::Win32::System::Ole::{
        DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, DROPEFFECT,
        DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
    };
    use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{
        BHID_DataObject, ILCreateFromPathW, ILFree, IShellItemArray,
        SHCreateShellItemArrayFromIDLists,
    };

    /// Says when the drag ends: with the button let go, or Esc.
    #[implement(IDropSource)]
    struct Source;

    impl IDropSource_Impl for Source_Impl {
        fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
            if escape.as_bool() {
                DRAGDROP_S_CANCEL
            } else if keys.0 & MK_LBUTTON.0 == 0 {
                DRAGDROP_S_DROP
            } else {
                S_OK
            }
        }

        fn GiveFeedback(&self, _effect: DROPEFFECT) -> HRESULT {
            DRAGDROP_S_USEDEFAULTCURSORS
        }
    }

    pub fn this_thread() -> u32 {
        // SAFETY: no arguments, no failure.
        unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }
    }

    pub fn run(paths: &[String], pressed_on: u32) {
        use windows::Win32::System::Threading::AttachThreadInput;
        // SAFETY: OLE is started and ended on this thread; each id list
        // made here is freed here; the interfaces are released when
        // dropped.
        unsafe {
            if OleInitialize(None).is_err() {
                return;
            }
            // Windows tells each thread about the keys and buttons pressed
            // on it only: without sharing the pressing thread's, the drag
            // would see no button held and end as it starts.
            let own = this_thread();
            let shared = AttachThreadInput(own, pressed_on, true).as_bool();
            let ids: Vec<*const ITEMIDLIST> = paths
                .iter()
                .map(|p| ILCreateFromPathW(&HSTRING::from(p.as_str())).cast_const())
                .filter(|p| !p.is_null())
                .collect();
            if !ids.is_empty() {
                let array: windows::core::Result<IShellItemArray> =
                    SHCreateShellItemArrayFromIDLists(&ids);
                for id in &ids {
                    ILFree(Some(*id));
                }
                let data: Option<IDataObject> = array
                    .ok()
                    .and_then(|a| a.BindToHandler(None, &BHID_DataObject).ok());
                if let Some(data) = data {
                    let source: IDropSource = Source.into();
                    let mut effect = DROPEFFECT::default();
                    let _ = DoDragDrop(
                        &data,
                        &source,
                        DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK,
                        &mut effect,
                    );
                }
            }
            if shared {
                let _ = AttachThreadInput(own, pressed_on, false);
            }
            OleUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_files_go_on_top_none_twice() {
        let dir = std::env::temp_dir().join(format!("vanta-shelf-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = |n: &str| {
            let p = dir.join(n);
            std::fs::write(&p, b"x").unwrap();
            p.display().to_string()
        };
        let (a, b, c) = (file("a.txt"), file("b.txt"), file("c.txt"));
        let mut shelf = Vec::new();
        add(&mut shelf, &[a.clone(), b.clone()], 10);
        assert_eq!(shelf, [b.clone(), a.clone()]);
        // Dropped again: moved to the top, not kept twice. A file that
        // isn't there is not kept.
        add(
            &mut shelf,
            &[
                a.to_uppercase(),
                dir.join("gone").display().to_string(),
                String::new(),
            ],
            10,
        );
        assert_eq!(shelf.len(), 2);
        assert!(shelf[0].eq_ignore_ascii_case(&a));
        add(&mut shelf, std::slice::from_ref(&c), 2);
        assert_eq!(shelf.len(), 2);
        assert_eq!(shelf[0], c);
        assert_eq!(name(&c), "c.txt");
        assert!(!drag(Vec::new()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
