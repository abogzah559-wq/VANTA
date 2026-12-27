//! Moves a file to the Recycle Bin, as File Explorer does, and back out of
//! it.
#![allow(unsafe_code)] // Win32 FFI below.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use windows::core::{implement, Ref, Result, HRESULT, HSTRING, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{
    FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
    IShellItem, SHCreateItemFromParsingName, FOFX_RECYCLEONDELETE, FOF_NOCONFIRMATION, FOF_SILENT,
    FOF_WANTNUKEWARNING, SIGDN_FILESYSPATH,
};

use crate::lock_ext::LockSafe;

/// A file in the Recycle Bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binned {
    /// Where it was.
    pub was: PathBuf,
    /// Where it is now: `$R` and the bin's own name for it.
    pub now: PathBuf,
}

impl Binned {
    /// Where the bin notes what it is and where it was.
    fn note(&self) -> Option<PathBuf> {
        let name = self.now.file_name()?.to_str()?;
        let rest = name.strip_prefix("$R")?;
        Some(self.now.with_file_name(format!("$I{rest}")))
    }

    /// Puts it back where it was, under its name.
    ///
    /// # Errors
    ///
    /// When the bin was emptied, or another file has its name by now.
    pub fn restore(&self) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};
        let note = self.note().ok_or(ErrorKind::InvalidData)?;
        if self.was.exists() {
            return Err(Error::from(ErrorKind::AlreadyExists));
        }
        if let Some(folder) = self.was.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::rename(&self.now, &self.was)?;
        // The file is back: a note left behind is Windows' to clear.
        let _ = std::fs::remove_file(note);
        Ok(())
    }
}

/// Moves `file` to its drive's Recycle Bin, and says where it is there;
/// nothing where there is no bin (a drive on another PC): Windows then asks
/// before it deletes the file for good. On a thread of its own: Windows
/// takes its time, and may ask.
///
/// # Errors
///
/// When it is not there, another program has it open, or the user said no.
pub fn recycle(file: &Path) -> Result<Option<Binned>> {
    let place = Arc::new(Mutex::new(None));
    // SAFETY: COM on this thread; the objects live through the calls.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        work.SetOperationFlags(
            FOF_NOCONFIRMATION | FOF_SILENT | FOF_WANTNUKEWARNING | FOFX_RECYCLEONDELETE,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(file.as_os_str()), None)?;
        let hears: IFileOperationProgressSink = Place(Arc::clone(&place)).into();
        work.DeleteItem(&item, &hears)?;
        work.PerformOperations()?;
        if work.GetAnyOperationsAborted()?.as_bool() {
            return Err(windows::Win32::Foundation::E_ABORT.into());
        }
    }
    let now = place.lock_safe().take();
    Ok(now.map(|now| Binned {
        was: file.to_path_buf(),
        now,
    }))
}

/// Hears from Windows where the file is in the bin.
#[implement(IFileOperationProgressSink)]
struct Place(Arc<Mutex<Option<PathBuf>>>);

/// Where `item` is on its drive.
fn path_of(item: &IShellItem) -> Option<PathBuf> {
    // SAFETY: the text Windows made is read and given back to it.
    unsafe {
        let text = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = text.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(text.0.cast()));
        path
    }
}

impl IFileOperationProgressSink_Impl for Place_Impl {
    fn PostDeleteItem(
        &self,
        _flags: u32,
        _item: Ref<IShellItem>,
        _done: HRESULT,
        made: Ref<IShellItem>,
    ) -> Result<()> {
        *self.0.lock_safe() = made.as_ref().and_then(path_of);
        Ok(())
    }

    fn StartOperations(&self) -> Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Where the bins of `drive` keep a file of this name: its entry and
    /// the file.
    fn in_the_bin(drive: &Path, name: &str) -> Vec<PathBuf> {
        let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let mut found = Vec::new();
        for bin in std::fs::read_dir(drive.join("$Recycle.Bin")).unwrap() {
            let Ok(entries) = std::fs::read_dir(bin.unwrap().path()) else {
                continue;
            };
            for entry in entries.flatten().map(|e| e.path()) {
                let file = entry.file_name().unwrap().to_string_lossy().into_owned();
                let Some(rest) = file.strip_prefix("$I") else {
                    continue;
                };
                let about = std::fs::read(&entry).unwrap_or_default();
                if about.windows(wide.len()).any(|w| w == wide) {
                    found.push(entry.with_file_name(format!("$R{rest}")));
                    found.push(entry);
                }
            }
        }
        found
    }

    /// A stand-in for the bin: the file is put back, and the bin's note of
    /// it is gone.
    #[test]
    fn a_file_is_put_back_where_it_was_but_never_over_another() {
        let dir = std::env::temp_dir().join(format!("bin-{}", std::process::id()));
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let (now, note) = (bin.join("$RAB12.mp4"), bin.join("$IAB12.mp4"));
        std::fs::write(&now, "a clip").unwrap();
        std::fs::write(&note, "where it was").unwrap();
        let was = dir.join("Game").join("a clip.mp4");
        let it = Binned {
            was: was.clone(),
            now: now.clone(),
        };
        it.restore().unwrap();
        assert_eq!(std::fs::read(&was).unwrap(), b"a clip");
        assert!(!now.exists() && !note.exists());
        // Another has its name; and what is no file of the bin's.
        std::fs::write(&now, "another").unwrap();
        assert!(it.restore().is_err());
        let other = Binned {
            was: dir.join("b.mp4"),
            now: was.clone(),
        };
        assert!(other.restore().is_err());
        assert_eq!(std::fs::read(&was).unwrap(), b"a clip");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The file goes to the bin and nowhere else, and comes back out of it;
    /// the test takes its own out of there again.
    #[test]
    #[ignore = "uses the Recycle Bin"]
    fn native_a_file_goes_to_the_recycle_bin() {
        let name = format!("vanta recycle test, {}.txt", std::process::id());
        let file = std::env::temp_dir().join(&name);
        std::fs::write(&file, "a test").unwrap();
        let there = recycle(&file).unwrap().expect("this drive has a bin");
        assert!(!file.exists());
        there.restore().unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"a test");
        let drive = file.ancestors().last().unwrap();
        assert_eq!(in_the_bin(drive, &name), Vec::<PathBuf>::new());
        recycle(&file).unwrap();
        let there = in_the_bin(drive, &name);
        assert_eq!(there.len(), 2, "{there:?}");
        assert_eq!(std::fs::read(&there[0]).unwrap(), b"a test");
        for f in &there {
            std::fs::remove_file(f).unwrap();
        }
        assert!(recycle(&file).is_err(), "it is not there");
    }
}
