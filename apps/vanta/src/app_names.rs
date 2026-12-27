//! What a program says it is in its file's version information: its own
//! name ("Counter-Strike 2" rather than `cs2.exe`), its maker and the
//! product it is part of.
#![allow(unsafe_code)] // Win32 FFI below.

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The program's own name from its version information (`FileDescription`).
pub fn file_description(path: &str) -> Option<String> {
    version_text(path, "FileDescription")
}

/// Who made the program and what product it is part of, from its version
/// information (`CompanyName`, `ProductName`).
pub fn maker_and_product(path: &str) -> (Option<String>, Option<String>) {
    (
        version_text(path, "CompanyName"),
        version_text(path, "ProductName"),
    )
}

/// How many of `len` UTF-16 characters from the address `at` are inside
/// `data`.
#[cfg(windows)]
fn within(data: &[u8], at: usize, len: usize) -> usize {
    let end = data.as_ptr() as usize + data.len();
    len.min(end.saturating_sub(at) / 2)
}

/// One text of the program's version information.
#[cfg(windows)]
fn version_text(path: &str, field: &str) -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };
    let wpath = wide(path);
    // SAFETY: `wpath` is a NUL-terminated UTF-16 string that lives across the
    // call; no handle out-param is asked for.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(wpath.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` is exactly `size` bytes, the length passed in, so
    // Windows writes only inside it; `wpath` is NUL-terminated.
    if unsafe { GetFileVersionInfoW(PCWSTR(wpath.as_ptr()), None, size, data.as_mut_ptr().cast()) }
        .is_err()
    {
        return None;
    }
    let query = |sub: &str| -> Option<(*mut std::ffi::c_void, u32)> {
        let wsub = wide(sub);
        let mut ptr = std::ptr::null_mut();
        let mut len = 0u32;
        // SAFETY: `data` holds the version block GetFileVersionInfoW filled
        // and outlives the call; `wsub` is NUL-terminated; `ptr`/`len` are
        // out-params. The pointer it returns points into `data`.
        let ok = unsafe {
            VerQueryValueW(
                data.as_ptr().cast(),
                PCWSTR(wsub.as_ptr()),
                &mut ptr,
                &mut len,
            )
        };
        (ok.as_bool() && !ptr.is_null() && len > 0).then_some((ptr, len))
    };
    // The first language/code page pair, else US English Unicode.
    let lang = query("\\VarFileInfo\\Translation")
        // Its length is in bytes; a malformed resource can be shorter than
        // the pair read below (#680).
        .filter(|&(_, len)| len >= 4)
        .map(|(ptr, _)| {
            // SAFETY: `ptr` points into `data`, alive for the whole function,
            // and the value is at least 4 bytes (checked above): two u16.
            let pair = unsafe { std::slice::from_raw_parts(ptr as *const u16, 2) };
            format!("{:04x}{:04x}", pair[0], pair[1])
        })
        .unwrap_or_else(|| "040904b0".to_owned());
    let (ptr, len) = query(&format!("\\StringFileInfo\\{lang}\\{field}"))?;
    // The length is the file's own word: no more than there is of `data`.
    let len = within(&data, ptr as usize, len as usize);
    // SAFETY: for a string value VerQueryValueW returns a pointer into `data`
    // (alive for the whole function), and `len` u16 from there are inside it.
    let chars = unsafe { std::slice::from_raw_parts(ptr as *const u16, len) };
    let text = String::from_utf16_lossy(chars);
    let text = text.split('\0').next().unwrap_or_default().trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(not(windows))]
fn version_text(_path: &str, _field: &str) -> Option<String> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn a_text_ends_with_its_file() {
        let data = [0u8; 10];
        let at = data.as_ptr() as usize;
        assert_eq!(within(&data, at + 4, 2), 2);
        assert_eq!(within(&data, at + 4, 4000), 3);
        assert_eq!(within(&data, at + 20, 1), 0);
    }

    /// Notepad is on every Windows machine, the CI runner included.
    fn notepad() -> String {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
        format!(r"{root}\System32\notepad.exe")
    }

    /// #702: the program's name is the one Windows itself reads from the
    /// file's version information.
    #[test]
    fn the_name_is_the_one_windows_reports() {
        let path = notepad();
        let out = std::process::Command::new(vanta_core::tweaks::system_tool("powershell"))
            .args([
                "-NoProfile",
                "-Command",
                &format!("(Get-Item '{path}').VersionInfo.FileDescription"),
            ])
            .output()
            .expect("powershell runs");
        let windows_says = String::from_utf8_lossy(&out.stdout).trim().to_string();
        let ours = file_description(&path).unwrap_or_default();
        // On a Windows in another display language the file's localized
        // name (e.g. Arabic) is read, where PowerShell reports the English
        // one; then only check that a name was found.
        let localized = !ours.trim_matches('\u{200e}').is_ascii();
        if localized && windows_says.is_ascii() {
            assert!(!ours.trim_matches('\u{200e}').is_empty());
        } else {
            assert_eq!(ours, windows_says);
        }
    }

    #[test]
    fn a_missing_file_has_none() {
        let gone = r"C:\no\such\program.exe";
        assert_eq!(file_description(gone), None);
    }
}
