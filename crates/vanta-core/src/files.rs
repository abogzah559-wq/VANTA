//! The files VANTA is made of (`03` F5): what the installer carries, where
//! each comes from in the project (`cargo xtask package`), and what of
//! VANTA it belongs to. One list for whoever packs them, puts them on a PC
//! and takes them off again.

/// What a file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// VANTA itself.
    Core,
    /// What works with Windows' own rights: only in a VANTA for everyone
    /// on the PC, whose folder only administrators can change.
    Machine,
    /// Clips, recordings and screenshots.
    Capture,
    /// The microphone's effect; only in a VANTA for everyone, as
    /// [`Part::Machine`].
    Microphone,
}

/// A file as it is named in VANTA's folder, and where it is in the
/// project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct File {
    pub name: &'static str,
    pub from: &'static str,
    pub part: Part,
}

const fn file(name: &'static str, from: &'static str, part: Part) -> File {
    File { name, from, part }
}

/// The processor driver's own setup: run when the readings are wanted.
pub const DRIVER: &str = "PawnIO_setup.exe";
/// The recorder.
pub const CAPTURE: &str = "vanta-capture.exe";
/// The frame rate service.
pub const SERVICE: &str = "vanta-fps.exe";
/// The microphone's effect.
pub const EFFECT: &str = "vanta_apo.dll";
/// The program itself.
pub const PROGRAM: &str = "vanta.exe";
/// The installer without the files it carries, which takes VANTA off again.
pub const UNINSTALLER: &str = "uninstall.exe";
/// One line, in the installer's zip: the version it carries.
pub const VERSION: &str = "version.txt";

/// Every file but the uninstaller, the themes last.
pub const FILES: &[File] = &[
    file(PROGRAM, "target/release/vanta.exe", Part::Core),
    file(
        "vanta-guard.exe",
        "target/release/vanta-guard.exe",
        Part::Core,
    ),
    file(
        "vanta-video.exe",
        "target/release/vanta-video.exe",
        Part::Core,
    ),
    file(
        "vanta_shell.dll",
        "target/release/vanta_shell_engine.dll",
        Part::Core,
    ),
    file("CHANGELOG.md", "CHANGELOG.md", Part::Core),
    file(
        "THIRD-PARTY-NOTICES.txt",
        "target/THIRD-PARTY-NOTICES.txt",
        Part::Core,
    ),
    file(SERVICE, "target/release/vanta-fps.exe", Part::Machine),
    file(DRIVER, "build/pawnio/PawnIO_setup.exe", Part::Machine),
    file(CAPTURE, "target/release/vanta-capture.exe", Part::Capture),
    file(EFFECT, "target/release/vanta_apo.dll", Part::Microphone),
];

/// Files and folders earlier versions had in VANTA's folder.
pub const GONE: &[&str] = &[
    "vanta-dock.exe",
    "vanta-files.exe",
    "vanta-service.exe",
    "vanta-wallpaper.exe",
    "MonoPosixHelper.dll",
    "libMonoPosixHelper.dll",
    "pawnio",
    "lhm",
    "themes/ember.vantatheme",
    "themes/cobalt.vantatheme",
    "themes/eclipse.vantatheme",
    "themes/dune.vantatheme",
    "themes/aurora.vantatheme",
    "themes/graphite.vantatheme",
    "themes/orchid.vantatheme",
    "themes/signal.vantatheme",
];

/// The folder earlier versions had their themes in, in VANTA's: it goes
/// once nothing of the person's is in it.
pub const THEMES: &str = "themes";

/// The programs among them: what may run from VANTA's folder.
pub fn programs() -> impl Iterator<Item = &'static str> {
    FILES
        .iter()
        .map(|f| f.name)
        .chain(GONE.iter().copied())
        .filter(|n| n.ends_with(".exe") && *n != DRIVER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_file_is_carried_once_and_its_source_is_known() {
        for (i, f) in FILES.iter().enumerate() {
            assert!(
                FILES[..i].iter().all(|g| g.name != f.name),
                "{} twice",
                f.name
            );
            assert!(!GONE.contains(&f.name), "{} is of earlier versions", f.name);
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for f in FILES.iter().filter(|f| !f.from.starts_with("target/")) {
            assert!(root.join(f.from).is_file(), "{}", f.from);
        }
    }

    #[test]
    fn what_may_run_is_named() {
        let all: Vec<&str> = programs().collect();
        for name in [
            PROGRAM,
            SERVICE,
            CAPTURE,
            "vanta-guard.exe",
            "vanta-dock.exe",
        ] {
            assert!(all.contains(&name), "{name}");
        }
        assert!(!all.contains(&DRIVER));
    }
}
