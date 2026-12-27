//! Copies files as File Explorer does: pasted in a folder, a chat or an
//! email they are the files themselves.

use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::System::Ole::CF_HDROP;

use crate::lock_ext::LockSafe;

/// Tests: what hears of the files in the clipboard's place.
pub type Taker = Box<dyn Fn(&[PathBuf]) + Send>;

static TAKER: Mutex<Option<Taker>> = Mutex::new(None);

/// Tests: `f` gets what is copied (none: the clipboard again).
pub fn use_taker(f: Option<Taker>) {
    *TAKER.lock_safe() = f;
}

/// What Windows calls `DROPFILES`: where the names begin, a point and a
/// word that say nothing here, and that the names are wide.
const HEAD: [u32; 5] = [20, 0, 0, 0, 1];

/// The files as the clipboard has them: each name with its end, and an end
/// more.
fn names(files: &[PathBuf]) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let wide = files
        .iter()
        .flat_map(|f| f.as_os_str().encode_wide().chain([0]));
    let head = HEAD.iter().flat_map(|n| n.to_le_bytes());
    head.chain(wide.chain([0]).flat_map(u16::to_le_bytes))
        .collect()
}

/// Puts these files on the clipboard; false when another program keeps it.
pub fn copy(files: &[PathBuf]) -> bool {
    if let Some(taker) = TAKER.lock_safe().as_ref() {
        taker(files);
        return true;
    }
    match vanta_capture::win::shots::put(CF_HDROP.0, &names(files)) {
        Ok(()) => true,
        Err(e) => {
            crate::log::error("copying files", &e);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_name_has_its_end_and_the_list_one_more() {
        let made = names(&[r"D:\a b.mp4".into(), "é".into()]);
        assert_eq!(made[..4], 20u32.to_le_bytes());
        assert_eq!(made[16..20], 1u32.to_le_bytes());
        let wide = made[20..].as_chunks::<2>().0;
        let text: Vec<u16> = wide.iter().map(|b| u16::from_le_bytes(*b)).collect();
        assert_eq!(String::from_utf16(&text).unwrap(), "D:\\a b.mp4\0é\0\0");
    }
}
