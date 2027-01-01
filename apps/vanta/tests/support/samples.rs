//! Themes for a test to wear: VANTA brings none of its own.

use std::path::Path;

/// The sample theme `id`, taken in as a person's into the data folder
/// `data`.
pub fn theme(data: &Path, id: &str) {
    let name = format!("{id}.vantatheme");
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/themes");
    std::fs::create_dir_all(data.join("themes")).unwrap();
    std::fs::copy(from.join(&name), data.join("themes").join(&name)).unwrap();
}
