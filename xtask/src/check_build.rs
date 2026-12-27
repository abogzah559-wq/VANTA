//! `cargo xtask check-build`: a finished release build is fit to ship.
//!
//! - every file the installer packs is there;
//! - no program or library needs a DLL Windows doesn't have: the Visual C++
//!   runtime (`vcruntime140.dll`, `msvcp140.dll`, …) is not on a clean
//!   Windows, so a program that imports it doesn't start there;
//! - the installer looks for no library beside itself: it runs with
//!   administrator rights from the downloads folder;
//! - the installed files take at most 60 MB and the installer, once
//!   `cargo xtask package` has made it, at most 25 MB, both without the
//!   model that takes the noise out of the microphone's sound.

use std::path::Path;

/// DLLs of the Visual C++ runtime and the debug CRT, by the start of their
/// name: none ships with Windows.
const NOT_IN_WINDOWS: &[&str] = &[
    "vcruntime",
    "msvcp",
    "concrt",
    "vccorlib",
    "vcomp",
    "mfc",
    "ucrtbased",
];

/// What the installer may load as it starts: libraries Windows keeps ready
/// itself (its "known DLLs", never looked for in a folder), and two that
/// bring nothing but `ntdll.dll` along.
const AT_THE_START: &[&str] = &[
    "advapi32.dll",
    "bcrypt.dll",
    "bcryptprimitives.dll",
    "combase.dll",
    "gdi32.dll",
    "imm32.dll",
    "kernel32.dll",
    "ntdll.dll",
    "ole32.dll",
    "oleaut32.dll",
    "rpcrt4.dll",
    "shell32.dll",
    "shlwapi.dll",
    "user32.dll",
    "ws2_32.dll",
];

const INSTALLED_MAX: u64 = 60 * 1024 * 1024;
const INSTALLER_MAX: u64 = 25 * 1024 * 1024;
/// The model, packed into the microphone's effect; what its nets hold does
/// not get smaller in the installer.
const MODEL: &str = "crates/vanta-denoise/model";

pub fn task_check_build() -> Result<(), String> {
    let root = crate::project_root();
    let mut problems = Vec::new();
    let mut installed = 0;
    for (name, rel) in crate::installer::carried() {
        let path = root.join(rel);
        let Ok(bytes) = std::fs::read(&path) else {
            problems.push(format!("{rel}: missing (run `cargo xtask build` first)"));
            continue;
        };
        installed += bytes.len() as u64;
        if !(name.ends_with(".exe") || name.ends_with(".dll")) {
            continue;
        }
        if name == vanta_core::files::UNINSTALLER {
            if let Some(why) = beside_itself(&bytes) {
                problems.push(format!("{rel}: {why}"));
            }
        }
        match imports(&bytes) {
            Ok(dlls) => {
                let foreign: Vec<&String> = dlls.iter().filter(|d| !in_windows(d)).collect();
                if !foreign.is_empty() {
                    problems.push(format!(
                        "{rel}: needs {} (not part of Windows)",
                        join(&foreign)
                    ));
                }
            }
            Err(e) => problems.push(format!("{rel}: {e}")),
        }
    }
    let model = nets(&root.join(MODEL))?;
    println!(
        "installed files: {} ({} of it the model)",
        mb(installed),
        mb(model)
    );
    if installed > INSTALLED_MAX + model {
        problems.push(format!(
            "the installed files take {}, more than {} and the model",
            mb(installed),
            mb(INSTALLED_MAX)
        ));
    }
    if let Some(installer) = installer_file(&root) {
        let size = std::fs::metadata(&installer).map_or(0, |m| m.len());
        println!("installer {}: {}", installer.display(), mb(size));
        if size > INSTALLER_MAX + model {
            problems.push(format!(
                "the installer is {}, more than {} and the model",
                mb(size),
                mb(INSTALLER_MAX)
            ));
        }
    }
    if problems.is_empty() {
        println!("check-build: fit to ship.");
        return Ok(());
    }
    for p in &problems {
        eprintln!("  {p}");
    }
    Err(format!("check-build: {} problem(s)", problems.len()))
}

/// How much the nets in `folder` take.
fn nets(folder: &Path) -> Result<u64, String> {
    let fault = |e| format!("{}: {e}", folder.display());
    let mut size = 0;
    for file in std::fs::read_dir(folder).map_err(fault)? {
        let file = file.map_err(fault)?;
        if file.path().extension().is_some_and(|e| e == "onnx") {
            size += file.metadata().map_err(fault)?.len();
        }
    }
    Ok(size)
}

/// The installer `cargo xtask package` made, if any.
fn installer_file(root: &Path) -> Option<std::path::PathBuf> {
    let path = root.join(crate::installer::INSTALLER);
    path.is_file().then_some(path)
}

fn in_windows(dll: &str) -> bool {
    let dll = dll.to_ascii_lowercase();
    !NOT_IN_WINDOWS.iter().any(|p| dll.starts_with(p))
}

fn join(dlls: &[&String]) -> String {
    dlls.iter()
        .map(|d| d.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
}

fn bad() -> String {
    "not a Windows program".to_owned()
}

/// A Windows program or library, as far as it is read here.
struct Pe<'a> {
    bytes: &'a [u8],
    /// Its data directories start here.
    directories: usize,
    wide: bool,
    /// Its table of sections, and how many they are.
    table: usize,
    sections: usize,
}

impl<'a> Pe<'a> {
    fn read(bytes: &'a [u8]) -> Result<Self, String> {
        let mut pe = Pe {
            bytes,
            directories: 0,
            wide: false,
            table: 0,
            sections: 0,
        };
        if bytes.get(..2) != Some(b"MZ") {
            return Err(bad());
        }
        let header = pe.u32_at(0x3c).ok_or_else(bad)? as usize;
        if bytes.get(header..header + 4) != Some(b"PE\0\0") {
            return Err(bad());
        }
        let coff = header + 4;
        pe.sections = pe.u16_at(coff + 2).ok_or_else(bad)? as usize;
        let optional_size = pe.u16_at(coff + 16).ok_or_else(bad)? as usize;
        let optional = coff + 20;
        // The data directories: after 96 bytes in PE32, 112 in PE32+.
        (pe.directories, pe.wide) = match pe.u16_at(optional).ok_or_else(bad)? {
            0x10b => (optional + 96, false),
            0x20b => (optional + 112, true),
            _ => return Err(bad()),
        };
        pe.table = optional + optional_size;
        Ok(pe)
    }

    fn u16_at(&self, at: usize) -> Option<u16> {
        let two = self.bytes.get(at..at + 2)?;
        Some(u16::from_le_bytes(two.try_into().ok()?))
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        let four = self.bytes.get(at..at + 4)?;
        Some(u32::from_le_bytes(four.try_into().ok()?))
    }

    /// Where data directory `i` points; 0 when it has none.
    fn directory(&self, i: usize) -> u32 {
        self.u32_at(self.directories + i * 8).unwrap_or(0)
    }

    fn offset_of(&self, rva: u32) -> Option<usize> {
        (0..self.sections).find_map(|i| {
            let s = self.table + i * 40;
            let size = self.u32_at(s + 8)?.max(self.u32_at(s + 16)?);
            let start = self.u32_at(s + 12)?;
            let raw = self.u32_at(s + 20)?;
            (rva >= start && rva < start + size).then(|| (raw + (rva - start)) as usize)
        })
    }

    fn name_at(&self, rva: u32) -> Option<String> {
        let rest = self.bytes.get(self.offset_of(rva)?..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    }
}

/// Whether Windows looks for what a program is linked with in its own
/// folder alone (`/DEPENDENTLOADFLAG:0x800`, kept in its load
/// configuration, data directory 10).
fn system_only(bytes: &[u8]) -> bool {
    const SEARCH_SYSTEM32: u16 = 0x800;
    let Ok(pe) = Pe::read(bytes) else {
        return false;
    };
    let field = if pe.wide { 78 } else { 54 };
    let flags = pe
        .offset_of(pe.directory(10))
        .and_then(|at| pe.u16_at(at + field));
    flags == Some(SEARCH_SYSTEM32)
}

/// Why a program may load a library that lies beside it as it starts.
fn beside_itself(bytes: &[u8]) -> Option<String> {
    if !system_only(bytes) {
        return Some("looks for libraries in its own folder".to_owned());
    }
    let started = Pe::read(bytes).and_then(|pe| imported(&pe, LINKED));
    let early: Vec<String> = match started {
        Ok(dlls) => dlls.into_iter().filter(|d| !at_the_start(d)).collect(),
        Err(e) => return Some(e),
    };
    (!early.is_empty()).then(|| {
        format!(
            "loads {} as it starts (delay it, `build.rs`)",
            join(&early.iter().collect::<Vec<_>>())
        )
    })
}

fn at_the_start(dll: &str) -> bool {
    let dll = dll.to_ascii_lowercase();
    dll.starts_with("api-ms-win-") || AT_THE_START.contains(&dll.as_str())
}

/// The DLLs a Windows program or library imports, directly or delayed, as
/// its import tables name them.
fn imports(bytes: &[u8]) -> Result<Vec<String>, String> {
    let pe = Pe::read(bytes)?;
    let mut dlls = imported(&pe, LINKED)?;
    dlls.extend(imported(&pe, DELAYED)?);
    Ok(dlls)
}

/// An import table: its data directory, the size of an entry, and where in
/// one the RVA of the library's name is.
type Table = (usize, usize, usize);
const LINKED: Table = (1, 20, 12);
const DELAYED: Table = (13, 32, 4);

fn imported(pe: &Pe, (directory, size, name_field): Table) -> Result<Vec<String>, String> {
    let mut dlls = Vec::new();
    let rva = pe.directory(directory);
    if rva == 0 {
        return Ok(dlls);
    }
    let Some(mut at) = pe.offset_of(rva) else {
        return Err(format!("import table {directory} is outside the file"));
    };
    loop {
        let name_rva = pe.u32_at(at + name_field).ok_or_else(bad)?;
        if name_rva == 0 {
            return Ok(dlls);
        }
        dlls.push(pe.name_at(name_rva).ok_or_else(bad)?);
        at += size;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_s_imports_are_read() {
        let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        let dlls = imports(&me).unwrap();
        assert!(
            dlls.iter().any(|d| d.eq_ignore_ascii_case("kernel32.dll")),
            "{dlls:?}"
        );
    }

    /// This program was linked without the switch; with its flags written
    /// where the linker keeps them, it is told.
    #[test]
    fn a_program_that_looks_only_in_windows_folder_is_told() {
        let mut me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        assert!(!system_only(&me));
        let pe = Pe::read(&me).unwrap();
        let at = pe.offset_of(pe.directory(10)).unwrap() + if pe.wide { 78 } else { 54 };
        me[at..at + 2].copy_from_slice(&0x800u16.to_le_bytes());
        assert!(system_only(&me));
        assert!(!system_only(b"hello"));
    }

    /// d3d11.dll would bring the dxgi.dll that lies beside the installer.
    #[test]
    fn only_what_windows_keeps_ready_is_loaded_at_the_start() {
        for ready in ["KERNEL32.dll", "api-ms-win-core-synch-l1-2-0.dll"] {
            assert!(at_the_start(ready), "{ready}");
        }
        for other in ["d3d11.dll", "dwmapi.dll", "version.dll"] {
            assert!(!at_the_start(other), "{other}");
        }
        let me = std::fs::read(std::env::current_exe().unwrap()).unwrap();
        assert!(beside_itself(&me).is_some(), "linked without the switch");
    }

    #[test]
    fn what_is_not_a_program_is_refused() {
        assert!(imports(b"hello").is_err());
        assert!(imports(b"MZ\0\0").is_err());
    }

    #[test]
    fn the_visual_cpp_runtime_is_not_part_of_windows() {
        assert!(!in_windows("VCRUNTIME140.dll"));
        assert!(!in_windows("vcruntime140_1.dll"));
        assert!(!in_windows("MSVCP140.dll"));
        assert!(in_windows("KERNEL32.dll"));
        assert!(in_windows("api-ms-win-crt-runtime-l1-1-0.dll"));
        assert!(in_windows("d3d11.dll"));
    }
}
