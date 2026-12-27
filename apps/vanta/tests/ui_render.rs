//! The Gallery rendered and measured (F1.12, `02` §12).
//!
//! - No text clipped at 85, 100 and 150 % in English or Arabic: every page
//!   is drawn at each scale while the toolkit notes every text it draws
//!   (`vanta_ui::clip`); a text cut with an ellipsis or with lines left
//!   out, or whose ink reaches past the surface it is drawn into, fails.
//! - Golden images: every page at rest at 100 %, English dark and Arabic
//!   light, against `tests/golden/`; at most 1 % of the pixels may differ.
//!   `VANTA_GOLDEN=write` writes them again.
#![cfg(windows)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::rc::Rc;
use std::time::Duration;

use vanta::ui_gallery::{Gallery, Options, Which};
use vanta_ui::clip;
use vanta_ui::tokens::Theme;
use vanta_ui::Ui;

/// `02` §12's scales.
const SCALES: [f32; 3] = [0.85, 1.0, 1.5];

fn open(ui: &Rc<Ui>, arabic: bool, theme: Theme, page: Which, scale: f32) -> Gallery {
    Gallery::open(
        ui,
        Options {
            arabic,
            theme,
            page,
            corner: Some(common::offscreen()),
            scale: Some(scale),
        },
    )
    .unwrap()
}

/// Runs until the counter is no longer read and nothing moves.
fn rest(ui: &Rc<Ui>, gallery: &Gallery) {
    let g = gallery.clone();
    assert!(
        ui.run_until(move || !g.counting(), Duration::from_secs(8))
            .unwrap(),
        "still counting: {}",
        gallery.reading()
    );
    let motion = Rc::clone(ui.motion());
    ui.run_until(move || motion.running() == 0, Duration::from_secs(2))
        .unwrap();
}

fn look(arabic: bool, page: Which, scale: f32) -> String {
    let language = if arabic { "ar" } else { "en" };
    format!("{page:?} {language} {:.0} %", scale * 100.0)
}

#[test]
fn no_text_is_clipped_at_any_scale_in_either_language() {
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(false));
    let mut clipped = Vec::new();
    let mut texts = 0;
    for arabic in [false, true] {
        for scale in SCALES {
            for page in Which::ALL {
                let at = look(arabic, page, scale);
                let gallery = open(&ui, arabic, Theme::Dark, page, scale);
                rest(&ui, &gallery);
                assert_eq!(gallery.window().scale(), scale, "{at}");
                clip::watch(true);
                ui.surfaces().redraw_all().unwrap();
                let drawn = clip::take();
                clip::watch(false);
                assert!(!drawn.is_empty(), "{at}: no text drawn");
                texts += drawn.len();
                for d in drawn.iter().filter(|d| d.clipped(scale)) {
                    clipped.push(format!(
                        "{at}: {:?}{} ink {:.1},{:.1} {:.1}×{:.1} in {:.1}×{:.1}",
                        d.text,
                        if d.cut { " cut" } else { "" },
                        d.ink.x,
                        d.ink.y,
                        d.ink.w,
                        d.ink.h,
                        d.room.w,
                        d.room.h
                    ));
                }
            }
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    eprintln!("{texts} texts drawn");
    assert!(
        clipped.is_empty(),
        "{} texts clipped:\n{}",
        clipped.len(),
        clipped.join("\n")
    );
}

// ------------------------------------------------------------ golden images

/// The pictures compared, and where they are kept.
const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden");

/// Of the pixels of a picture, the share that may differ from its golden
/// one (`03` F1.12: tolerance 1 %).
const TOLERANCE: f64 = 0.01;

/// The same on a server, for the page as a whole: its Windows is another
/// than the pictures were made on, draws a letter's edges a little
/// otherwise and has no transparency.
const SERVER_TOLERANCE: f64 = 0.03;

/// Each page in English dark and Arabic light: both directions, both
/// themes.
const GOLDEN_LOOKS: [(bool, Theme, &str); 2] = [
    (false, Theme::Dark, "en-dark"),
    (true, Theme::Light, "ar-light"),
];

/// The share of the pixels in `r` (pixels, clamped to the pictures) whose
/// colour differs between two pictures of one size.
fn differing_in(a: &image::RgbaImage, b: &image::RgbaImage, r: [u32; 4]) -> f64 {
    let (w, h) = a.dimensions();
    let (x0, y0) = (r[0].min(w), r[1].min(h));
    let (x1, y1) = ((r[0] + r[2]).min(w), (r[1] + r[3]).min(h));
    let mut differ = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            if a.get_pixel(x, y).0[..3] != b.get_pixel(x, y).0[..3] {
                differ += 1;
            }
        }
    }
    let pixels = (x1 - x0) * (y1 - y0);
    f64::from(differ) / f64::from(pixels.max(1))
}

/// The window's client area at rest, RGBA.
fn picture(ui: &Rc<Ui>, gallery: &Gallery) -> image::RgbaImage {
    ui.run_until(|| false, Duration::from_millis(150)).unwrap();
    let i = common::capture(gallery.window().hwnd().unwrap(), true).unwrap();
    let mut rgba = i.bgra;
    for p in rgba.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
    image::RgbaImage::from_raw(i.width as u32, i.height as u32, rgba).unwrap()
}

/// Writes `shot` as a PNG at `path`, as small as it compresses.
fn save(shot: &image::RgbaImage, path: &str) {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    std::fs::create_dir_all(GOLDEN).unwrap();
    // Opaque: its colours alone.
    let rgb = image::DynamicImage::ImageRgba8(shot.clone()).to_rgb8();
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    PngEncoder::new_with_quality(file, CompressionType::Best, FilterType::Adaptive)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
}

/// Every page at rest at 100 % against its golden picture: at most 1 % of
/// its pixels differ. Motion is reduced (the Glass page's pattern stands
/// still) and what moves without end stands at its first frame. `VANTA_GOLDEN=write` writes
/// the pictures again.
#[test]
fn every_page_looks_as_its_golden_picture() {
    let _only = common::exclusive();
    let write = std::env::var("VANTA_GOLDEN").is_ok_and(|v| v == "write");
    let server = common::server::server();
    let tolerance = if server { SERVER_TOLERANCE } else { TOLERANCE };
    let ui = Ui::new().unwrap();
    ui.motion().force_reduced(Some(true));
    vanta_ui::motion::hold_endless(true);
    let mut off = Vec::new();
    let mut worst = (0.0, String::new());
    let mut widgets = 0;
    for (arabic, theme, look) in GOLDEN_LOOKS {
        for page in Which::ALL {
            let name = format!("{}-{look}", page.arg());
            let gallery = open(&ui, arabic, theme, page, 1.0);
            rest(&ui, &gallery);
            let shot = picture(&ui, &gallery);
            let path = format!("{GOLDEN}/{name}.png");
            if write {
                save(&shot, &path);
                continue;
            }
            let golden = match image::open(&path) {
                Ok(g) => g.to_rgba8(),
                Err(e) => {
                    off.push(format!("{name}: {e}"));
                    continue;
                }
            };
            if golden.dimensions() != shot.dimensions() {
                off.push(format!(
                    "{name}: {:?}, golden {:?}",
                    shot.dimensions(),
                    golden.dimensions()
                ));
                continue;
            }
            // The page, then each widget on it: its frame as assistive
            // technology reads it, where it shows in the window itself.
            let s = gallery.snapshot().expect("the Gallery's elements");
            let mut parts = vec![(
                String::from("the page"),
                [0, 0, shot.width(), shot.height()],
            )];
            let shown = s.elements.iter().filter(|e| e.part.is_none() && e.shows());
            for e in shown.filter(|_| !server) {
                let v = e.visible();
                let px = |d: f32| d.max(0.0).round() as u32;
                let r = [
                    px(v.x),
                    px(v.y),
                    px(v.x + v.w) - px(v.x),
                    px(v.y + v.h) - px(v.y),
                ];
                let what = format!("{:?} {:?}", e.control(), e.access.name);
                parts.push((what, r));
            }
            widgets += parts.len() - 1;
            let mut wrong = Vec::new();
            for (what, r) in parts {
                let share = differing_in(&shot, &golden, r);
                if share > worst.0 {
                    worst = (share, format!("{name}: {what}"));
                }
                if share > tolerance {
                    wrong.push(format!("{what}: {:.2} %", share * 100.0));
                }
            }
            if !wrong.is_empty() {
                let seen = std::env::temp_dir().join(format!("vanta-golden-{name}.png"));
                let _ = shot.save(&seen);
                off.push(format!(
                    "{name} (seen: {}): {}",
                    seen.display(),
                    wrong.join("; ")
                ));
            }
        }
    }
    vanta::i18n::set_language("en");
    ui.motion().force_reduced(None);
    vanta_ui::motion::hold_endless(false);
    eprintln!(
        "{widgets} widgets compared; most differing: {} ({:.3} %)",
        worst.1,
        worst.0 * 100.0
    );
    assert!(
        off.is_empty(),
        "{} pictures off:\n{}",
        off.len(),
        off.join("\n")
    );
}

#[test]
fn differing_counts_pixels_whose_colour_changed() {
    let a = image::RgbaImage::from_raw(
        2,
        2,
        vec![0, 0, 0, 255, 9, 9, 9, 255, 1, 2, 3, 255, 0, 0, 0, 0],
    );
    let b = image::RgbaImage::from_raw(
        2,
        2,
        vec![0, 0, 0, 0, 9, 9, 8, 255, 1, 2, 3, 255, 0, 0, 0, 0],
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(differing_in(&a, &b, [0, 0, 2, 2]), 0.25);
    // Only what is in the rectangle, clamped to the pictures.
    assert_eq!(differing_in(&a, &b, [1, 0, 1, 1]), 1.0);
    assert_eq!(differing_in(&a, &b, [0, 1, 9, 9]), 0.0);
}
