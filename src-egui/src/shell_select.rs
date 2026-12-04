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
