//! Small things every part uses: the log, the tree dump, wide strings and
//! VANTA's values in the registry.
use crate::KEY;
use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

/// A line in `%TEMP%\vanta-shell.log`, for when the look doesn't show.
pub(crate) fn log(line: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join("vanta-shell.log");
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 256 * 1024) {
        let _ = std::fs::remove_file(&path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "{line}");
    }
}

/// A line of the tree dump (`%TEMP%\\vanta-tree.log`), made only while
/// `%TEMP%\\vanta-tree.on` exists (for writing looks).
pub(crate) fn tree_log(line: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(std::env::temp_dir().join("vanta-tree.log"))
    {
        let _ = writeln!(f, "{line}");
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The text VANTA keeps as `name` under `HKCU\Software\VANTA\Shell`.
pub(crate) fn reg_text(name: &str) -> Option<String> {
    let key = wide(KEY);
    let name = wide(name);
    let mut size = 0u32;
    // SAFETY: a size query (no buffer).
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size as *mut u32),
        )
    }
    .is_ok();
    if !ok || size < 2 {
        return None;
    }
    let mut buf = vec![0u16; size as usize / 2 + 1];
    let mut size2 = (buf.len() * 2) as u32;
    // SAFETY: a sized buffer and its byte size.
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut size2 as *mut u32),
        )
    }
    .is_ok();
    if !ok {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// Keeps `value` as `name` under `HKCU\Software\VANTA\Shell`, for VANTA to
/// read.
pub(crate) fn reg_set_text(name: &str, value: &str) {
    let key = wide(KEY);
    let name = wide(name);
    let value = wide(value);
    // SAFETY: NUL-terminated strings alive for the call, and the value's
    // size in bytes.
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            PCWSTR(key.as_ptr()),
            PCWSTR(name.as_ptr()),
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            (value.len() * 2) as u32,
        )
    };
}
