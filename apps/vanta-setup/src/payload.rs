//! The files the installer carries: a zip pressed onto the end of the
//! program itself (`vanta_core::pack`, `cargo xtask package`). A development
//! build reads them from the installer named by `VANTA_SETUP_FROM` instead.

use std::io::{Cursor, Read};
use std::path::Path;

use crate::options::Options;
use vanta_core::files::{FILES, UNINSTALLER, VERSION};

/// See the module.
pub struct Payload(zip::ZipArchive<Cursor<Vec<u8>>>);

/// The variable a development build reads its files from.
#[cfg(debug_assertions)]
pub const FROM: &str = "VANTA_SETUP_FROM";

impl Payload {
    /// The files this program carries.
    pub fn open() -> Result<Self, String> {
        #[cfg(debug_assertions)]
        if let Some(from) = std::env::var_os(FROM) {
            return Self::from_file(Path::new(&from));
        }
        // Windows says where the program that runs is now; the path it was
        // started from may be another file's meanwhile.
        let me = crate::processes::program(std::process::id()).ok_or("where am I?")?;
        Self::from_file(&me)
    }

    pub fn from_file(path: &Path) -> Result<Self, String> {
        let files = vanta_core::pack::carried(path)
            .map_err(|e| e.to_string())?
            .ok_or("this program carries no files")?;
        let zip = zip::ZipArchive::new(Cursor::new(files)).map_err(|e| e.to_string())?;
        let mut payload = Self(zip);
        for name in FILES.iter().map(|f| f.name).chain([UNINSTALLER]) {
            if payload.0.by_name(name).is_err() {
                return Err(format!("{name} is missing in it"));
            }
        }
        Ok(payload)
    }

    /// The version it puts on the PC.
    pub fn version(&mut self) -> String {
        let mut text = String::new();
        if let Ok(mut f) = self.0.by_name(VERSION) {
            let _ = f.read_to_string(&mut text);
        }
        match text.trim() {
            "" => vanta::update_check::APP_VERSION.to_owned(),
            version => version.to_owned(),
        }
    }

    /// How much room what `o` installs takes on the drive, bytes.
    pub fn size(&mut self, o: &Options) -> u64 {
        o.files()
            .map(|f| f.name)
            .chain([UNINSTALLER])
            .filter_map(|n| self.0.by_name(n).ok().map(|f| f.size()))
            .sum()
    }

    /// Writes `name` to the new file `to`. Its contents are checked against
    /// the zip's sums while they are read.
    pub fn write(&mut self, name: &str, to: &Path) -> Result<(), String> {
        let said = |e: &dyn std::fmt::Display| format!("{name}: {e}");
        let mut from = self.0.by_name(name).map_err(|e| said(&e))?;
        let mut out = std::fs::File::create(to).map_err(|e| said(&e))?;
        std::io::copy(&mut from, &mut out).map_err(|e| said(&e))?;
        out.sync_all().map_err(|e| said(&e))
    }
}

/// A program that carries made-up files, as `cargo xtask package` makes one.
#[cfg(test)]
pub(crate) fn made_up(to: &Path, version: &str, names: &[&str]) -> std::path::PathBuf {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in names {
        zip.start_file(*name, options).unwrap();
        zip.write_all(format!("{name} {version}").as_bytes())
            .unwrap();
    }
    zip.start_file(VERSION, options).unwrap();
    zip.write_all(version.as_bytes()).unwrap();
    let zip = zip.finish().unwrap().into_inner();
    let program = vec![0x4d; 70_000];
    std::fs::write(to, vanta_core::pack::add(program, &zip).unwrap()).unwrap();
    to.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_installer_missing_a_file_is_refused() {
        let dir = std::env::temp_dir().join(format!("vanta-setup-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut names: Vec<&str> = FILES.iter().map(|f| f.name).collect();
        let short = made_up(&dir.join("short.exe"), "1.0.0", &names);
        assert!(Payload::from_file(&short).is_err(), "no uninstaller");
        names.push(UNINSTALLER);
        let packed = made_up(&dir.join("whole.exe"), "1.0.0", &names);
        let mut payload = Payload::from_file(&packed).expect("a carried payload opens");
        assert_eq!(payload.version(), "1.0.0");
        // What removes it takes its room too, as Windows' list says.
        let mut o = Options::first(None);
        let long = |names: &mut dyn Iterator<Item = &str>| {
            names.map(|n| format!("{n} 1.0.0").len()).sum::<usize>() as u64
        };
        let all = long(&mut o.files().map(|f| f.name).chain([UNINSTALLER]));
        assert_eq!(payload.size(&o), all);
        o.set_everyone(false);
        assert!(payload.size(&o) < all);
        let to = dir.join("vanta.exe");
        payload.write("vanta.exe", &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"vanta.exe 1.0.0");
        // A byte of it changed on the way: refused, not installed.
        let whole = std::fs::read(&packed).unwrap();
        for at in (70_000..whole.len()).step_by(97) {
            let mut changed = whole.clone();
            changed[at] ^= 0x10;
            std::fs::write(&packed, &changed).unwrap();
            let read = Payload::from_file(&packed).and_then(|mut p| p.write("vanta.exe", &to));
            let same = std::fs::read(&to).unwrap() == b"vanta.exe 1.0.0";
            assert!(read.is_err() || same, "byte {at}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
