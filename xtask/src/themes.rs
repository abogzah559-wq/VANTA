//! `cargo xtask themes [--out <folder>] [--only <id>] [--frames <n>]`:
//! the eight sample themes the tests wear (`04` S6: Ember, Cobalt, Eclipse, Dune,
//! Aurora, Graphite, Orchid, Signal), drawn here from primitives (halftone
//! dot fields over two-colour gradients, drifting grain, an eclipse, a
//! planet, a horizon), each a still and a 6-s loop that ends where it
//! starts, encoded to H.264 by Windows' Media Foundation, into
//! `apps/vanta/fixtures/themes/<id>.vantatheme` (`vanta_core::theme`).
//! They are not part of VANTA: a person's themes are their own.
//!
//! `cargo xtask themes --personal <file> [--media <folder>]`: a theme for
//! each picture and video in `PLAN-3/refs/media/` that `RIGHTS.md` keeps
//! local, all in one `.vantatheme` for the user's own PC; it never enters
//! git, the installer or a release.

use std::f32::consts::TAU;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use vanta_core::theme::{self, Kind, Media, Pack, Theme};

/// The loops: as large as the open island at 150 % (301 DIP), and small:
/// the eight take about 1 MB. Drawn in a frame 960 wide whatever the size.
const W: u32 = 640;
const H: u32 = 360;
const ART_W: f32 = 960.0;
const FPS: u32 = 30;
const SECONDS: u32 = 6;
/// The encoder's quality, 0 to 100: its lowest, which keeps the dots
/// sharp at the surfaces' sizes (Cobalt, the costliest, 324 KB a loop; at
/// 33, 785 KB).
const QUALITY: u32 = 0;

/// The command line.
struct Ask {
    out: PathBuf,
    only: Option<String>,
    frames: Option<u32>,
    personal: Option<PathBuf>,
    media: PathBuf,
}

fn ask(args: &[String]) -> Result<Ask, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut a = Ask {
        out: root.join("apps/vanta/fixtures/themes"),
        only: None,
        frames: None,
        personal: None,
        media: root.join("..").join("PLAN-3").join("refs").join("media"),
    };
    let mut i = 0;
    while i < args.len() {
        let value = || {
            args.get(i + 1)
                .cloned()
                .ok_or(format!("{} needs a value", args[i]))
        };
        match args[i].as_str() {
            "--out" => a.out = PathBuf::from(value()?),
            "--only" => a.only = Some(value()?),
            "--frames" => a.frames = Some(value()?.parse().map_err(|e| format!("--frames: {e}"))?),
            "--personal" => a.personal = Some(PathBuf::from(value()?)),
            "--media" => a.media = PathBuf::from(value()?),
            other => return Err(format!("unknown argument {other}")),
        }
        i += 2;
    }
    Ok(a)
}

pub fn task_themes(args: &[String]) -> Result<(), String> {
    let a = ask(args)?;
    if let Some(file) = &a.personal {
        return personal::make(&a.media, file);
    }
    fs::create_dir_all(&a.out).map_err(|e| format!("{}: {e}", a.out.display()))?;
    for art in ART {
        if a.only.as_deref().is_some_and(|o| o != art.id) {
            continue;
        }
        let frames = a.frames.unwrap_or(FPS * SECONDS);
        let file = a.out.join(format!("{}.{}", art.id, theme::EXTENSION));
        make(art, frames, &file)?;
        let size = fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        println!("themes: {} ({} KB)", file.display(), size / 1024);
    }
    Ok(())
}

/// One of VANTA's themes, drawn by `draw`.
struct Art {
    id: &'static str,
    en: &'static str,
    ar: &'static str,
    draw: fn(f32, f32, f32) -> [f32; 3],
    /// The point kept in view.
    focus: [f32; 2],
}

const ART: &[Art] = &[
    Art {
        id: "ember",
        en: "Ember",
        ar: "جمر",
        draw: ember,
        focus: [0.62, 0.55],
    },
    Art {
        id: "cobalt",
        en: "Cobalt",
        ar: "كوبالت",
        draw: cobalt,
        focus: [0.5, 0.5],
    },
    Art {
        id: "eclipse",
        en: "Eclipse",
        ar: "كسوف",
        draw: eclipse,
        focus: [0.66, 0.42],
    },
    Art {
        id: "dune",
        en: "Dune",
        ar: "كثيب",
        draw: dune,
        focus: [0.5, 0.62],
    },
    Art {
        id: "aurora",
        en: "Aurora",
        ar: "شفق",
        draw: aurora,
        focus: [0.5, 0.4],
    },
    Art {
        id: "graphite",
        en: "Graphite",
        ar: "جرافيت",
        draw: graphite,
        focus: [0.5, 0.5],
    },
    Art {
        id: "orchid",
        en: "Orchid",
        ar: "أوركيد",
        draw: orchid,
        focus: [0.4, 0.45],
    },
    Art {
        id: "signal",
        en: "Signal",
        ar: "إشارة",
        draw: signal,
        focus: [0.3, 0.6],
    },
];

fn make(art: &Art, frames: u32, file: &Path) -> Result<(), String> {
    let video = std::env::temp_dir().join(format!("vanta-theme-{}.mp4", art.id));
    let mut grid: Option<theme::Grid> = None;
    let mut still = Vec::new();
    let mut colours = None;
    let pictures = (0..frames).map(|i| {
        let t = i as f32 / (FPS * SECONDS) as f32;
        let rgba = render(art.draw, W, H, t);
        let g = theme::grid(&rgba, W, H);
        match &mut grid {
            Some(all) => all.merge(&g),
            None => grid = Some(g),
        }
        if i == 0 {
            colours = Some(theme::colours(&rgba));
            still = rgba.clone();
        }
        rgba
    });
    encode::h264(&video, W, H, FPS, QUALITY, FPS * SECONDS, pictures)
        .map_err(|e| format!("{}: {e}", video.display()))?;
    let mp4 = fs::read(&video).map_err(|e| format!("{}: {e}", video.display()))?;
    let _ = fs::remove_file(&video);
    let still = jpeg(&still, W, H)?;
    let t = Theme {
        id: art.id.into(),
        name: [
            ("en".to_string(), art.en.to_string()),
            ("ar".to_string(), art.ar.to_string()),
        ]
        .into(),
        media: Media {
            file: "loop.mp4".into(),
            kind: Kind::Video,
            width: W,
            height: H,
        },
        still: "still.jpg".into(),
        focus: art.focus,
        zoom: 1.0,
        vignette: 0.0,
        halftone: false,
        grid: grid.ok_or("no frame")?,
        colours: colours.ok_or("no frame")?,
        credit: None,
    };
    let pack = Pack {
        format: theme::FORMAT,
        themes: vec![t],
    };
    zip(file, &pack, &[("loop.mp4", &mp4), ("still.jpg", &still)])
}

/// `pack` and its files as a `.vantatheme`.
fn zip(file: &Path, pack: &Pack, files: &[(&str, &[u8])]) -> Result<(), String> {
    Pack::read(&pack.write())?;
    let f = fs::File::create(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut z = zip::ZipWriter::new(f);
    let text = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    // Media is compressed already.
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let err = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    z.start_file(theme::MANIFEST, text).map_err(|e| err(&e))?;
    z.write_all(pack.write().as_bytes()).map_err(|e| err(&e))?;
    for (name, bytes) in files {
        z.start_file(*name, stored).map_err(|e| err(&e))?;
        z.write_all(bytes).map_err(|e| err(&e))?;
    }
    z.finish().map_err(|e| err(&e))?;
    Ok(())
}

/// A still as a JPEG (grain keeps a PNG large).
fn jpeg(rgba: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88)
        .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
        .map_err(|e| e.to_string())?;
    Ok(out)
}

/// A frame `w` × `h` at `t` (0 to 1 of the loop), RGBA.
fn render(draw: fn(f32, f32, f32) -> [f32; 3], w: u32, h: u32, t: f32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    // Drawn in a frame 960 wide whatever the size, so the still is the
    // loop's first frame made smaller.
    let k = ART_W / w as f32;
    for y in 0..h {
        for x in 0..w {
            let c = draw((x as f32 + 0.5) * k, (y as f32 + 0.5) * k, t);
            for v in c {
                px.push((v.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
            px.push(255);
        }
    }
    px
}

// Primitives. Every motion is periodic in the loop (t: 0 to 1), so the
// last frame leads into the first. What moves over the whole frame moves
// as one piece (a drift), which a video keeps small; what changes shape
// changes in a small part of it.

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn rgb(hex: u32) -> [f32; 3] {
    [
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
    ]
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn hash(x: i32, y: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
    n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
    ((n ^ (n >> 16)) & 0xFFFF) as f32 / 65535.0
}

/// The halftone screen at 45°, (u, v) in cells: a cell's corners lie
/// `STEP` pixels apart across and down, so a move of `STEP` pixels each
/// way lands the screen on itself.
const STEP: u32 = 9;
const CELL: f32 = STEP as f32 * std::f32::consts::SQRT_2;
/// A drifting field moves a pixel across and a pixel down each frame:
/// whole pixels, which a video repeats rather than draws again. In the
/// loop's frames that is this many cells along the screen.
const DRIFT: i32 = (FPS * SECONDS * ART_W as u32 / W / STEP) as i32;
/// Grain specks a cell, each way.
const SPECKS: f32 = 6.0;
/// What a still picture's grain repeats after, cells (not in view).
const STILL_GRAIN: i32 = 1000;

fn screen(x: f32, y: f32) -> (f32, f32) {
    let r = std::f32::consts::FRAC_1_SQRT_2;
    ((x + y) * r / CELL, (y - x) * r / CELL)
}

/// The point at screen cells (u, v).
fn point(u: f32, v: f32) -> (f32, f32) {
    let r = std::f32::consts::FRAC_1_SQRT_2 * CELL;
    ((u - v) * r, (u + v) * r)
}

/// Grain over `c`: specks on the screen's own axes, repeating every
/// `cells` cells along it (so a drift of `cells` leaves it as it was).
fn grain(c: [f32; 3], x: f32, y: f32, cells: i32) -> [f32; 3] {
    let (u, v) = screen(x, y);
    let across = ((u * SPECKS).floor() as i32).rem_euclid(cells * SPECKS as i32);
    let g = (hash(across, (v * SPECKS).floor() as i32) - 0.5) * 0.05;
    c.map(|v| v + g)
}

/// `ink` dots on `paper`, each as large as `amount` (0 to 1, read at the
/// cell's middle in screen cells) makes it.
fn halftone(
    x: f32,
    y: f32,
    amount: impl Fn(f32, f32) -> f32,
    paper: [f32; 3],
    ink: [f32; 3],
) -> [f32; 3] {
    let (u, v) = screen(x, y);
    let (cu, cv) = (u.floor() + 0.5, v.floor() + 0.5);
    let r = amount(cu, cv).clamp(0.0, 1.0).sqrt() * 0.62;
    let d = ((u - cu).powi(2) + (v - cv).powi(2)).sqrt();
    let edge = 1.0 / CELL;
    mix(paper, ink, 1.0 - smooth(r - edge, r + edge, d))
}

/// A point of a drifting field at `t`: `DRIFT` cells along the screen at
/// the loop's end, where the screen and all on it (a function of `v`, and
/// of `u` repeating every `DRIFT` cells) land on themselves.
fn drifted(x: f32, y: f32, t: f32) -> (f32, f32) {
    // A pixel of the video, in the frame drawn in.
    let pixel = ART_W / W as f32;
    let moved = (t * (FPS * SECONDS) as f32).round() * pixel;
    (x - moved, y - moved)
}

fn glow(x: f32, y: f32, cx: f32, cy: f32, r: f32) -> f32 {
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt() / r;
    (1.0 - d).max(0.0).powi(2)
}

fn wave(t: f32) -> f32 {
    (t * TAU).sin()
}

// The eight themes (x, y in a 960 × 540 frame).

/// A sun setting over the sea in halftone; the sea's light shimmers.
fn ember(x: f32, y: f32, t: f32) -> [f32; 3] {
    let sun = |u: f32, v: f32| {
        let (x, y) = point(u, v);
        let sky = smooth(540.0, 100.0, y) * 0.2;
        (glow(x, y, 600.0, 330.0, 540.0) * 1.25 + sky).min(1.0)
    };
    let base = mix(
        rgb(0x1E0603),
        rgb(0x8C2A0C),
        smooth(0.0, 540.0, y) * 0.6 + 0.2,
    );
    let sky = grain(halftone(x, y, sun, base, rgb(0xFFB070)), x, y, STILL_GRAIN);
    if y <= 380.0 {
        return sky;
    }
    // The sea: darker, the sun's path on it in bands that move down.
    let path = glow(x, 380.0, 600.0, 380.0, 190.0) * smooth(540.0, 380.0, y);
    let ripple = (0.5 + 0.5 * wave(t - (y - 380.0) / 40.0)).powi(2);
    mix(
        mix(sky, rgb(0x120402), 0.55),
        rgb(0xFFC890),
        path * ripple * 0.7,
    )
}

/// A river of light across a blue halftone, its dots drifting along it.
fn cobalt(x: f32, y: f32, t: f32) -> [f32; 3] {
    let (x, y) = drifted(x, y, t);
    let river = |u: f32, v: f32| {
        let swell = 0.8 + 0.2 * (u / DRIFT as f32 * TAU).cos();
        0.95 * (-((v + 12.0) / 13.0).powi(2)).exp() * swell
    };
    grain(
        halftone(x, y, river, rgb(0x1A27B8), rgb(0xF2EAD8)),
        x,
        y,
        DRIFT,
    )
}

/// A total eclipse over standing stones; the corona turns, stars blink.
fn eclipse(x: f32, y: f32, t: f32) -> [f32; 3] {
    let (cx, cy, r) = (630.0, 230.0, 92.0);
    let d = ((x - cx).powi(2) + (y - cy).powi(2)).sqrt();
    let sky = mix(rgb(0x03050C), rgb(0x0B1430), smooth(0.0, 540.0, y));
    let star = {
        let (sx, sy) = ((x / 6.0).floor() as i32, (y / 6.0).floor() as i32);
        if hash(sx, sy) > 0.985 {
            0.5 + 0.5 * wave(t + hash(sy, sx))
        } else {
            0.0
        }
    };
    let mut c = mix(sky, rgb(0xCFD8FF), star * 0.7);
    // Twelve rays turning a twelfth of a turn: the same picture again.
    let a = (y - cy).atan2(x - cx) + t * TAU / 12.0;
    let rays = ((a * 12.0).cos() * 0.5 + 0.5).powi(3);
    let corona = ((1.0 - (d - r) / 150.0).max(0.0)).powi(3) * (0.55 + 0.45 * rays);
    c = mix(c, rgb(0x9DB6FF), corona);
    c = mix(c, rgb(0xF4F7FF), smooth(6.0, 0.0, (d - r).abs()));
    if d < r - 1.0 {
        c = rgb(0x010103);
    }
    let ground = 470.0 + 8.0 * (x / 90.0).sin();
    if y > ground {
        c = mix(rgb(0x0A1238), rgb(0x020309), smooth(ground, 540.0, y));
    }
    grain(c, x, y, STILL_GRAIN)
}

/// A pale planet over dunes; light runs along the ridges.
fn dune(x: f32, y: f32, t: f32) -> [f32; 3] {
    let sky = mix(rgb(0x1C4B55), rgb(0xF0C79B), smooth(40.0, 360.0, y));
    let (px, py, pr) = (300.0, 170.0, 120.0);
    let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
    let mut c = sky;
    if d < pr {
        let lit = smooth(pr, -pr * 0.3, x - px + 40.0);
        c = mix(mix(sky, rgb(0xD9E2DC), 0.35), rgb(0xF4EFE2), lit * 0.8);
    }
    c = mix(c, sky, smooth(pr - 1.5, pr + 0.5, d));
    let ridges = [
        (330.0, 26.0, 0.9, 0xE7B98A, 0xB07A4E),
        (380.0, 30.0, 1.4, 0xD9A473, 0x8E5B36),
        (440.0, 36.0, 2.1, 0xC48A5A, 0x6E4127),
    ];
    for (base, amp, f, light, shade) in ridges {
        let top = base + amp * (x / 160.0 * f).sin() + amp * 0.4 * (x / 57.0 * f).cos();
        let slope = (x / 160.0 * f).cos();
        let crest = (0.5 + 0.5 * wave(t - x / 480.0)).powi(6) * smooth(top + 18.0, top, y) * 0.25;
        let sand = mix(rgb(shade), rgb(light), 0.5 + 0.5 * slope + crest);
        c = mix(c, sand, smooth(top - 0.75, top + 0.75, y));
    }
    grain(c, x, y, STILL_GRAIN)
}

/// Curtains of light over dark hills, swaying.
fn aurora(x: f32, y: f32, t: f32) -> [f32; 3] {
    let mut c = mix(rgb(0x02090E), rgb(0x062430), smooth(0.0, 540.0, y));
    for (k, colour) in [(0.0, 0x2BF5B0), (1.0, 0x37C6FF), (2.0, 0x9A6BFF)] {
        let centre = 170.0 + 60.0 * k + 30.0 * wave(t + x / 960.0 + k / 3.0);
        let band = (1.0 - ((y - centre) / 70.0).abs()).max(0.0).powi(2);
        let curtain = 0.65 + 0.35 * (x / 60.0 + k).sin().abs();
        c = mix(c, rgb(colour), band * curtain * 0.75);
    }
    let hill = 470.0 + 25.0 * (x / 210.0).sin() + 12.0 * (x / 77.0).cos();
    c = mix(c, rgb(0x01060A), smooth(hill - 0.75, hill + 0.75, y));
    grain(c, x, y, STILL_GRAIN)
}

/// A sheen over a graphite halftone, its dots drifting through it.
fn graphite(x: f32, y: f32, t: f32) -> [f32; 3] {
    let (x, y) = drifted(x, y, t);
    let sheen = |u: f32, v: f32| {
        let swell = 0.85 + 0.15 * (u / DRIFT as f32 * TAU + 1.0).cos();
        (0.08 + 0.55 * (-((v - 6.0) / 16.0).powi(2)).exp()) * swell
    };
    let (_, v) = screen(x, y);
    let base = mix(rgb(0x0F1012), rgb(0x2E3136), smooth(-53.0, 30.0, v));
    grain(halftone(x, y, sheen, base, rgb(0xC9CDD4)), x, y, DRIFT)
}

/// A ringed planet in a halftone halo; light runs round its ring.
fn orchid(x: f32, y: f32, t: f32) -> [f32; 3] {
    let base = mix(
        rgb(0x1C0A2E),
        rgb(0x7A1E6E),
        smooth(0.0, 1300.0, x + y * 0.5),
    );
    let (px, py, pr) = (380.0, 250.0, 110.0);
    let d = ((x - px).powi(2) + (y - py).powi(2)).sqrt();
    let halo = |u: f32, v: f32| {
        let (x, y) = point(u, v);
        glow(x, y, px, py, pr * 2.4) * 0.5
    };
    let mut c = halftone(x, y, halo, base, rgb(0xFFC2E8));
    // The planet, lit from the upper left.
    let (nx, ny) = ((x - px) / pr, (y - py) / pr);
    let depth = (1.0 - nx * nx - ny * ny).max(0.0).sqrt();
    let lit = smooth(-0.3, 0.9, -0.6 * nx - 0.45 * ny + 0.5 * depth);
    let body = mix(rgb(0x3A1450), rgb(0xFFD6F0), lit);
    c = grain(
        mix(c, body, smooth(pr + 0.75, pr - 0.75, d)),
        x,
        y,
        STILL_GRAIN,
    );
    // The ring, in front of the planet's lower half; a glint goes round it.
    let (ex, ey) = ((x - px) / (pr * 2.0), (y - py - 6.0) / (pr * 0.42));
    let ring = smooth(0.07, 0.0, ((ex * ex + ey * ey).sqrt() - 1.0).abs());
    if ring > 0.0 && (y > py || d > pr) {
        let at = ey.atan2(ex) / TAU - t;
        let glint = (0.5 + 0.5 * (at * TAU).cos()).powi(12);
        c = mix(c, rgb(0xF6D3FF), ring * (0.7 + 0.3 * glint));
    }
    c
}

/// A mast's light sending rings over a city's night.
fn signal(x: f32, y: f32, t: f32) -> [f32; 3] {
    let (tx, ty) = (290.0, 330.0);
    let sky = mix(rgb(0x040A14), rgb(0x10243A), smooth(0.0, 400.0, y));
    let d = ((x - tx).powi(2) + (y - ty).powi(2)).sqrt();
    // Rings leaving the mast, one ring's spacing in the loop.
    let spacing = 90.0;
    let phase = (d - t * spacing).rem_euclid(spacing) / spacing;
    let fade = (1.0 - d / 700.0).max(0.0).powi(2);
    let ring = (0.5 + 0.5 * (phase * TAU).cos()).powi(8) * fade;
    let mut c = mix(sky, rgb(0xFFB02E), ring * 0.5);
    c = mix(
        c,
        rgb(0x1A1F2A),
        smooth(3.0, 2.0, (x - tx).abs()) * smooth(ty, ty + 1.0, y),
    );
    c = mix(
        c,
        rgb(0xFFD58A),
        glow(x, y, tx, ty, 26.0) * (0.75 + 0.25 * wave(t)),
    );
    let roofs = 420.0 - 18.0 * hash((x / 23.0) as i32, 7).powi(2);
    if y > roofs {
        c = mix(rgb(0x070B12), rgb(0x020305), smooth(roofs, 540.0, y));
    }
    grain(c, x, y, STILL_GRAIN)
}

/// H.264 through Media Foundation's sink writer.
mod encode {
    use std::path::Path;

    use windows::core::HSTRING;
    use windows::Win32::Media::MediaFoundation::{
        eAVEncCommonRateControlMode_Quality, CODECAPI_AVEncCommonQuality,
        CODECAPI_AVEncCommonRateControlMode, CODECAPI_AVEncMPVGOPSize, IMFAttributes, IMFMediaType,
        MFCreateAttributes, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample,
        MFCreateSinkWriterFromURL, MFMediaType_Video, MFShutdown, MFStartup, MFVideoFormat_H264,
        MFVideoFormat_RGB32, MFVideoInterlace_Progressive, MFSTARTUP_FULL, MF_MT_AVG_BITRATE,
        MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_INTERLACE_MODE,
        MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO, MF_MT_SUBTYPE,
        MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_VERSION,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

    /// Writes `frames` (RGBA, `w` × `h`) to `path` as an MP4.
    #[allow(unsafe_code)]
    pub fn h264(
        path: &Path,
        w: u32,
        h: u32,
        fps: u32,
        quality: u32,
        gop: u32,
        frames: impl Iterator<Item = Vec<u8>>,
    ) -> windows::core::Result<()> {
        // SAFETY: COM and Media Foundation started on this thread and
        // shut down before it returns; each buffer is written within the
        // length it was made with.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
            let mut attributes: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attributes, 1)?;
            let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
            // The software encoder: the same file on every computer.
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 0)?;
            let _ = std::fs::remove_file(path);
            let writer =
                MFCreateSinkWriterFromURL(&HSTRING::from(path.as_os_str()), None, &attributes)?;
            let size = (u64::from(w) << 32) | u64::from(h);
            let rate = (u64::from(fps) << 32) | 1;
            let square = (1u64 << 32) | 1;
            let out: IMFMediaType = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            // The type wants a bitrate; the quality decides.
            out.SetUINT32(&MF_MT_AVG_BITRATE, 1_000_000)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            out.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            out.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, square)?;
            let stream = writer.AddStream(&out)?;
            let input: IMFMediaType = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            input.SetUINT64(&MF_MT_FRAME_SIZE, size)?;
            input.SetUINT64(&MF_MT_FRAME_RATE, rate)?;
            input.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, square)?;
            // Rows from the top down.
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, w * 4)?;
            // By quality (Windows' encoder does not keep to a bitrate for
            // these pictures), one key frame for the whole loop, which
            // repeats rather than seeks.
            let mut params: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut params, 3)?;
            let params = params.ok_or_else(windows::core::Error::empty)?;
            params.SetUINT32(
                &CODECAPI_AVEncCommonRateControlMode,
                eAVEncCommonRateControlMode_Quality.0 as u32,
            )?;
            params.SetUINT32(&CODECAPI_AVEncCommonQuality, quality)?;
            params.SetUINT32(&CODECAPI_AVEncMPVGOPSize, gop)?;
            writer.SetInputMediaType(stream, &input, &params)?;
            writer.BeginWriting()?;
            let length = w * h * 4;
            let duration = 10_000_000i64 / i64::from(fps);
            for (i, rgba) in frames.enumerate() {
                let buffer = MFCreateMemoryBuffer(length)?;
                let mut data = std::ptr::null_mut();
                buffer.Lock(&mut data, None, None)?;
                let out = std::slice::from_raw_parts_mut(data, length as usize);
                // RGBA to blue-green-red-unused.
                for (o, p) in out
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip(rgba.as_chunks::<4>().0)
                {
                    o.copy_from_slice(&[p[2], p[1], p[0], 255]);
                }
                buffer.Unlock()?;
                buffer.SetCurrentLength(length)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(i as i64 * duration)?;
                sample.SetSampleDuration(duration)?;
                writer.WriteSample(stream, &sample)?;
            }
            writer.Finalize()?;
            drop(writer);
            let _ = MFShutdown();
            Ok(())
        }
    }
}

/// The user's own themes, from the media `RIGHTS.md` keeps local.
mod personal {
    use std::path::Path;

    use vanta_core::theme::{self, Kind, Media, Pack, Theme};

    /// The local-only files, as `RIGHTS.md` lists them, and their names.
    const FILES: &[(&str, &str, &str)] = &[
        ("theme2.mp4", "Theme 2", "ثيم 2"),
        ("theme3.mp4", "Theme 3", "ثيم 3"),
        ("theme4.mp4", "Theme 4", "ثيم 4"),
        ("theme5.mp4", "Theme 5", "ثيم 5"),
        ("halftone-statue.jpg", "Halftone statue", "تمثال نقطي"),
        ("halftone-launch.jpg", "Halftone launch", "إطلاق نقطي"),
    ];

    pub fn make(media: &Path, out: &Path) -> Result<(), String> {
        let rights = std::fs::read_to_string(media.join("RIGHTS.md"))
            .map_err(|e| format!("{}: {e}", media.join("RIGHTS.md").display()))?;
        let mut themes = Vec::new();
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for (file, en, ar) in FILES {
            // Only what the rights file still keeps local.
            let line = rights.lines().find(|l| l.contains(file)).unwrap_or("");
            if !line.contains("local only") {
                return Err(format!("{file}: RIGHTS.md does not keep it local"));
            }
            let path = media.join(file);
            let stem = file.split('.').next().unwrap_or(file);
            let id = format!("personal-{stem}");
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let video = file.ends_with(".mp4");
            let (w, h, grid, colours, still) = if video {
                // Frame by frame: a whole video would not fit in memory.
                let mut grid: Option<theme::Grid> = None;
                let mut first: Option<(u32, u32, Vec<u8>)> = None;
                crate::video::each_frame(&path, |w, h, mut px| {
                    for p in px.as_chunks_mut::<4>().0.iter_mut() {
                        p.swap(0, 2);
                        p[3] = 255;
                    }
                    let g = theme::grid(&px, w, h);
                    match &mut grid {
                        Some(all) => all.merge(&g),
                        None => grid = Some(g),
                    }
                    if first.is_none() {
                        first = Some((w, h, px));
                    }
                })?;
                let (w, h, first) = first.ok_or("no frame")?;
                let colours = theme::colours(&first);
                let small = image::imageops::thumbnail(
                    &image::RgbaImage::from_raw(w, h, first).ok_or("frame size")?,
                    w / 2,
                    h / 2,
                );
                let jpeg = super::jpeg(small.as_raw(), w / 2, h / 2)?;
                let name = format!("{stem}-still.jpg");
                files.push((name.clone(), jpeg));
                (w, h, grid.ok_or("no frame")?, colours, name)
            } else {
                let picture = image::load_from_memory(&bytes)
                    .map_err(|e| e.to_string())?
                    .to_rgba8();
                let (w, h) = picture.dimensions();
                (
                    w,
                    h,
                    theme::grid(picture.as_raw(), w, h),
                    theme::colours(picture.as_raw()),
                    file.to_string(),
                )
            };
            files.push((file.to_string(), bytes));
            themes.push(Theme {
                id,
                name: [
                    ("en".to_string(), en.to_string()),
                    ("ar".to_string(), ar.to_string()),
                ]
                .into(),
                media: Media {
                    file: file.to_string(),
                    kind: if video { Kind::Video } else { Kind::Image },
                    width: w,
                    height: h,
                },
                still,
                focus: [0.5, 0.5],
                zoom: 1.0,
                vignette: 0.0,
                halftone: false,
                grid,
                colours,
                credit: Some("Local only: not for release (refs/media/RIGHTS.md)".into()),
            });
            println!("themes: {file}");
        }
        let pack = Pack {
            format: theme::FORMAT,
            themes,
        };
        let refs: Vec<(&str, &[u8])> = files
            .iter()
            .map(|(n, b)| (n.as_str(), b.as_slice()))
            .collect();
        super::zip(out, &pack, &refs)?;
        println!("themes: {}", out.display());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_theme_s_loop_ends_where_it_starts() {
        // The frame after the last is the first: drawn at t = 1 it is the
        // picture drawn at t = 0.
        for art in ART {
            for (x, y) in [(10.5, 10.5), (480.5, 270.5), (900.5, 500.5), (333.5, 123.5)] {
                let (a, b) = ((art.draw)(x, y, 0.0), (art.draw)(x, y, 1.0));
                let d = a
                    .iter()
                    .zip(&b)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f32::max);
                assert!(d < 1e-3, "{} at ({x}, {y}): {a:?} vs {b:?}", art.id);
            }
        }
    }

    #[test]
    fn every_theme_has_both_names_and_a_focus_inside() {
        for art in ART {
            assert!(!art.en.is_empty() && !art.ar.is_empty(), "{}", art.id);
            assert!(
                art.focus.iter().all(|v| (0.0..=1.0).contains(v)),
                "{}",
                art.id
            );
        }
        assert_eq!(ART.len(), 8);
    }
}
