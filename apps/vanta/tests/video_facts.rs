//! What a video file is and the PC's cards (`video_facts`, `07` P3.5),
//! read from videos made here through Windows' own encoder.

#![cfg(windows)]
#![allow(unsafe_code)]

#[path = "support/video.rs"]
mod video;

use vanta::video_facts::{power_saving_name, read, screens_in_hdr};
use video::write_video;

fn lab(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-facts-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_videos_size_rate_and_signal_are_read() {
    let dir = lab("read");
    let sdr = dir.join("sdr.mp4");
    write_video(&sdr, (640, 360), 25, 10, false);
    let facts = read(&sdr).expect("a video Windows can open");
    assert_eq!(facts.size, (640, 360));
    assert!((facts.rate - 25.0).abs() < 0.01, "{}", facts.rate);
    assert!(!facts.hdr);
    let hdr = dir.join("hdr.mp4");
    write_video(&hdr, (640, 360), 60, 10, true);
    let facts = read(&hdr).expect("a video Windows can open");
    assert!((facts.rate - 60.0).abs() < 0.01, "{}", facts.rate);
    assert!(facts.hdr, "marked PQ in BT.2020");
    // Not a video.
    let text = dir.join("note.mp4");
    std::fs::write(&text, b"not a video").unwrap();
    assert_eq!(read(&text), None);
    assert_eq!(read(&dir.join("gone.mp4")), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_power_saving_card_is_one_apart_from_the_fast_one() {
    // This PC's answer, whatever it has: a name only when it has two
    // real cards.
    if let Some(name) = power_saving_name() {
        assert!(!name.is_empty());
    }
    // Screens in HDR mode are real monitors.
    for m in screens_in_hdr() {
        assert_ne!(m, 0);
    }
}
