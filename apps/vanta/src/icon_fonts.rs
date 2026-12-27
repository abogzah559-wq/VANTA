//! The fonts the icon drawings write with, from this PC: Bahnschrift, Segoe
//! UI and, when it is installed, Thmanyah. No font travels with VANTA.

#![allow(unsafe_code)] // Mapping the font files, below.

use resvg::usvg;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// Where Windows keeps fonts: everyone's, then this user's.
fn font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(w) = std::env::var_os("WINDIR") {
        dirs.push(PathBuf::from(w).join("Fonts"));
    }
    if let Some(l) = std::env::var_os("LOCALAPPDATA") {
        dirs.push(PathBuf::from(l).join(r"Microsoft\Windows\Fonts"));
    }
    dirs
}

/// The fonts the clock may use, read once.
pub(crate) fn fonts() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        const WANTED: [&str; 7] = [
            "bahnschrift.ttf",
            "seguivar.ttf",
            "segoeui.ttf",
            "segoeuib.ttf",
            "seguisb.ttf",
            "segoeuil.ttf",
            "segoeuisl.ttf",
        ];
        for dir in font_dirs() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if WANTED.contains(&name.as_str()) || name.starts_with("thmanyah") {
                    let _ = db.load_font_file(entry.path());
                }
            }
        }
        // Each font file is opened once and stays mapped: otherwise it is
        // opened again for every piece of text drawn.
        let ids: Vec<_> = db.faces().map(|f| f.id).collect();
        for id in ids {
            // SAFETY: the mapped files are Windows' own installed fonts,
            // which aren't rewritten while they are in use.
            let _ = unsafe { db.make_shared_face_data(id) };
        }
        Arc::new(db)
    })
    .clone()
}
