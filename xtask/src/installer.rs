//! `cargo xtask package`: makes VANTA's own installer out of a finished
//! release build. The files are zipped and the zip is pressed onto the end of
//! `vanta-setup.exe` (`vanta_core::pack`), which reads it from itself when
//! run. A `.sha256` file beside it holds its checksum.

use crate::project_root;
use std::io::Write;
use std::path::{Path, PathBuf};
use vanta_core::files;

/// The official PawnIO setup this build ships, by its SHA-256.
const PAWNIO_SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";

/// Everything the installer carries: VANTA's files, and itself without them,
/// which is the uninstaller. As (name in the installer, where it is in the
/// project).
pub(crate) fn carried() -> impl Iterator<Item = (&'static str, &'static str)> {
    files::FILES
        .iter()
        .map(|f| (f.name, f.from))
        .chain([(files::UNINSTALLER, SETUP)])
}

/// The installer before it carries anything.
const SETUP: &str = "target/release/vanta-setup.exe";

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

/// The version, from `apps/vanta/Cargo.toml`. The installer's own is the
/// same: it is what Windows shows of the file that was downloaded.
fn app_version(root: &Path) -> Result<String, String> {
    let version = |rel: &str| {
        let manifest =
            std::fs::read_to_string(root.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
        version_in(&manifest).ok_or_else(|| format!("no version in {rel}"))
    };
    let (app, setup) = ("apps/vanta/Cargo.toml", "apps/vanta-setup/Cargo.toml");
    let (is, says) = (version(app)?, version(setup)?);
    if is == says {
        Ok(is)
    } else {
        Err(format!("{app} says {is}, {setup} says {says}"))
    }
}

/// Where the installer is written, from the project's root. Not beside
/// [`SETUP`]: to Windows both have one name.
pub(crate) const INSTALLER: &str = "target/installer/VANTA-Setup.exe";

pub fn task_package() -> Result<(), String> {
    let root = project_root();
    let version = app_version(&root)?;

    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        // Pressed whole, below.
        .compression_method(zip::CompressionMethod::Stored);
    for (name, rel) in carried() {
        let bytes = read(&root, rel)?;
        if name == files::DRIVER {
            let found = hex(ring::digest::digest(&ring::digest::SHA256, &bytes).as_ref());
            if found != PAWNIO_SHA256 {
                return Err(format!("{rel} is not the pinned PawnIO setup ({found})"));
            }
        }
        zip.start_file(name, options).map_err(|e| e.to_string())?;
        zip.write_all(&bytes).map_err(|e| e.to_string())?;
    }
    zip.start_file(files::VERSION, options)
        .map_err(|e| e.to_string())?;
    zip.write_all(version.as_bytes())
        .map_err(|e| e.to_string())?;
    let payload = zip.finish().map_err(|e| e.to_string())?.into_inner();

    let out = vanta_core::pack::add(read(&root, SETUP)?, &payload)?;
    let to: PathBuf = root.join(INSTALLER);
    if let Some(folder) = to.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    std::fs::write(&to, &out).map_err(|e| format!("{}: {e}", to.display()))?;
    let sum = hex(ring::digest::digest(&ring::digest::SHA256, &out).as_ref());
    let name = to
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let sum_file = to.with_extension("exe.sha256");
    std::fs::write(&sum_file, format!("{sum}  {name}\n"))
        .map_err(|e| format!("{}: {e}", sum_file.display()))?;
    println!("{}", to.display());
    println!("{}", sum_file.display());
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
    fn the_app_and_its_installer_have_one_version() {
        app_version(&project_root()).unwrap();
    }

    /// The installer once was written over the program it is made of, and
    /// the next one carried the one before.
    #[test]
    fn the_installer_is_no_file_it_is_made_of() {
        let same = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        assert!(carried().all(|(_, from)| !same(from, INSTALLER)));
    }

    #[test]
    fn bytes_are_written_as_lowercase_hex() {
        assert_eq!(hex(&[0x1f, 0x00, 0xab]), "1f00ab");
    }
}
