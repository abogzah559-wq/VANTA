//! Opens a file's folder with the file picked out, the way "Show in folder"
//! works everywhere in Windows (also for paths with spaces, which
//! `explorer /select,` mishandles once quoted).

/// Shows `path` selected in its folder. Falls back to just the folder.
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn show_in_folder(path: &std::path::Path) {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let path = path.to_path_buf();
    // On its own thread: COM wants an apartment, and the shell may take a
    // moment to answer.
    let _ = std::thread::Builder::new()
        .name("show-in-folder".into())
        .spawn(move || {
            // SAFETY: COM on this thread; the item list is freed after use.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                let pidl = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
                if pidl.is_null() {
                    if let Some(dir) = path.parent() {
                        let _ = std::process::Command::new("explorer.exe").arg(dir).spawn();
                    }
                    return;
                }
                let _ = SHOpenFolderAndSelectItems(pidl, None, 0);
                ILFree(Some(pidl));
            }
        });
}

#[cfg(not(windows))]
pub fn show_in_folder(_path: &std::path::Path) {}

/// Moves `path` to the Recycle Bin, quietly; `false` if Windows refused
/// (the file is still in use, say).
#[cfg(windows)]
#[allow(unsafe_code)]
pub fn recycle(path: &std::path::Path) -> bool {
    use windows::Win32::UI::Shell::{
        SHFileOperationW, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, FO_DELETE,
        SHFILEOPSTRUCTW,
    };
    // A double-NUL-terminated list of one path.
    let from: Vec<u16> = path
        .as_os_str()
        .encode_wide_vec()
        .into_iter()
        .chain([0, 0])
        .collect();
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI).0 as u16,
        ..Default::default()
    };
    // SAFETY: `from` is double-NUL-terminated and outlives the call.
    let r = unsafe { SHFileOperationW(&mut op) };
    r == 0 && !op.fAnyOperationsAborted.as_bool()
}

#[cfg(not(windows))]
pub fn recycle(path: &std::path::Path) -> bool {
    std::fs::remove_file(path).is_ok()
}

#[cfg(windows)]
trait EncodeWideVec {
    fn encode_wide_vec(&self) -> Vec<u16>;
}

#[cfg(windows)]
impl EncodeWideVec for std::ffi::OsStr {
    fn encode_wide_vec(&self) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        self.encode_wide().collect()
    }
}
