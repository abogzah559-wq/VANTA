//! `cargo xtask installer`: makes VANTA's own installer out of a finished
//! release build. The files are zipped and the zip is added to the end of
//! `vanta-setup.exe`, which reads it from itself when run.

use crate::project_root;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The official PawnIO setup this build ships, by its SHA-256.
const PAWNIO_SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";

/// What goes in, as (name in the installer, where it is in the project).
const FILES: &[(&str, &str)] = &[
    ("vanta.exe", "target/release/vanta.exe"),
    ("vanta-video.exe", "target/release/vanta-video.exe"),
    ("vanta-capture.exe", "target/release/vanta-capture.exe"),
    ("vanta-fps.exe", "target/release/vanta-fps.exe"),
    ("vanta-dock.exe", "target/release/vanta-dock.exe"),
    ("vanta_shell.dll", "target/release/vanta_shell.dll"),
    ("CHANGELOG.md", "CHANGELOG.md"),
    ("THIRD-PARTY-NOTICES.txt", "target/THIRD-PARTY-NOTICES.txt"),
    ("PawnIO_setup.exe", "build/pawnio/PawnIO_setup.exe"),
    // The installer without its files is the uninstaller.
    ("uninstall.exe", "target/release/vanta-setup.exe"),
];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The version in the app's Cargo.toml: the first `version = "…"` line.
fn version_in(manifest: &str) -> Option<String> {
    manifest.lines().find_map(|l| {
        let rest = l
            .trim()
            .strip_prefix("version")?
            .trim_start()
            .strip_prefix('=')?;
        Some(rest.trim().trim_matches('"').to_owned())
    })
}

fn read(root: &Path, rel: &str) -> Result<Vec<u8>, String> {
    std::fs::read(root.join(rel)).map_err(|e| format!("{rel}: {e}"))
}

pub fn task_installer() -> Result<(), String> {
    let root = project_root();
    let manifest = std::fs::read_to_string(root.join("src-egui/Cargo.toml"))
        .map_err(|e| format!("src-egui/Cargo.toml: {e}"))?;
    let version = version_in(&manifest).ok_or("no version in src-egui/Cargo.toml")?;

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, rel) in FILES {
        let bytes = read(&root, rel)?;
        if *name == "PawnIO_setup.exe" {
            let found = hex(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref());
            if found != PAWNIO_SHA256 {
                return Err(format!("{rel} is not the pinned PawnIO setup ({found})"));
            }
        }
        zip.start_file(*name, options).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.start_file("version.txt", options)
        .map_err(|e| e.to_string())?;
    zip.write_all(version.as_bytes())
        .map_err(|e| e.to_string())?;
    let payload = zip.finish().map_err(|e| e.to_string())?.into_inner();

    let mut out = read(&root, "target/release/vanta-setup.exe")?;
    out.extend_from_slice(&payload);
    let to: PathBuf = root.join(format!("target/release/VANTA_{version}_x64-installer.exe"));
    std::fs::write(&to, out).map_err(|e| format!("{}: {e}", to.display()))?;
    println!("{}", to.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_is_the_first_version_line() {
        let text =
            "[package]\nname = \"x\"\nversion = \"1.2.3\"\n[dependencies]\nversion = \"9\"\n";
        assert_eq!(version_in(text).as_deref(), Some("1.2.3"));
        assert_eq!(version_in("[package]\nname = \"x\"\n"), None);
    }

    #[test]
    fn bytes_are_written_as_lowercase_hex() {
        assert_eq!(hex(&[0x1f, 0x00, 0xab]), "1f00ab");
    }
}
