//! The icon pipeline (`07` P1.2) over 40 varied icons: flat, glossy,
//! tiny sources, see-through, white and dark shapes on clear, and
//! pictures. Each is set by one of ten styles; the sizes the `.ico` holds
//! (96, 48, 32 and 16 pixels) are laid out on one sheet and compared with
//! its golden picture (`tests/golden/icons.png`); `VANTA_GOLDEN=write`
//! writes it again. And Windows reads the `.ico` back as written.
#![cfg(windows)]

use vanta::icon_art::{self, ico, Border, Canvas, Fill, Glass, GlyphColour, Plate, Style, MASTER};

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/icons.png");
const LUCIDE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/vanta-ui/icons/lucide"
);

/// The sizes shown on the sheet, as the `.ico` holds them.
const SHOWN: [u32; 4] = [96, 48, 32, 16];
const COLUMNS: u32 = 4;
const GAP: u32 = 12;

/// A Lucide icon's drawing, without its own `<svg>` element.
fn lucide(name: &str) -> String {
    let text = std::fs::read_to_string(format!("{LUCIDE}/{name}.svg")).unwrap();
    let open = text.find('>').unwrap() + 1;
    let close = text.rfind("</svg>").unwrap();
    text[open..close].to_owned()
}

/// A Lucide icon drawn in `colour` (and `opacity`) on a 256-unit square,
/// over `under` (SVG drawn first).
fn picture(under: &str, glyph: &str, colour: &str, opacity: f32, glyph_side: f32) -> String {
    let k = glyph_side / 24.0;
    let at = (256.0 - glyph_side) / 2.0;
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256">{under}<g transform="translate({at} {at}) scale({k})" fill="none" stroke="{colour}" stroke-opacity="{opacity}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{}</g></svg>"#,
        lucide(glyph)
    )
}

/// A flat tile of `fill`.
fn tile(fill: &str, opacity: f32) -> String {
    format!(
        r#"<rect x="8" y="8" width="240" height="240" rx="56" fill="{fill}" fill-opacity="{opacity}"/>"#
    )
}

/// A glossy tile: a gradient from `top` to `bottom` with a sheen.
fn glossy(top: &str, bottom: &str) -> String {
    format!(
        r##"<defs><linearGradient id="g" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="{top}"/><stop offset="1" stop-color="{bottom}"/></linearGradient></defs><rect x="8" y="8" width="240" height="240" rx="56" fill="url(#g)"/><ellipse cx="128" cy="64" rx="104" ry="52" fill="#ffffff" fill-opacity="0.35"/>"##
    )
}

/// The 40 sources: name, SVG, the side it is drawn at.
fn sources() -> Vec<(String, String, u32)> {
    let mut out = Vec::new();
    let flat = [
        ("#E5484D", "play", "#ffffff"),
        ("#0A84FF", "search", "#ffffff"),
        ("#30D158", "headphones", "#ffffff"),
        ("#FF9F0A", "sun", "#ffffff"),
        ("#BF5AF2", "palette", "#ffffff"),
        ("#1C1C1E", "gamepad-2", "#ffffff"),
        ("#F2F2F7", "settings", "#1C1C1E"),
        ("#FFD60A", "bell", "#1C1C1E"),
    ];
    for (fill, glyph, colour) in flat {
        out.push((
            format!("flat {glyph}"),
            picture(&tile(fill, 1.0), glyph, colour, 1.0, 140.0),
            256,
        ));
    }
    let shiny = [
        ("#5AC8FA", "#007AFF", "wifi"),
        ("#FF6482", "#D70015", "heart-pulse"),
        ("#7CE07C", "#248A3D", "monitor"),
        ("#FFB340", "#C93400", "cpu"),
        ("#B79CFF", "#5E5CE6", "keyboard"),
        ("#8E8E93", "#3A3A3C", "wrench"),
    ];
    for (top, bottom, glyph) in shiny {
        out.push((
            format!("glossy {glyph}"),
            picture(&glossy(top, bottom), glyph, "#ffffff", 1.0, 140.0),
            256,
        ));
    }
    let tiny = [
        (16, "play", "#E5484D"),
        (16, "mic", "#0A84FF"),
        (20, "video", "#30D158"),
        (24, "plane", "#FF9F0A"),
        (32, "lock", "#5E5CE6"),
        (48, "pin", "#1C1C1E"),
    ];
    for (side, glyph, fill) in tiny {
        out.push((
            format!("tiny {side} {glyph}"),
            picture(&tile(fill, 1.0), glyph, "#ffffff", 1.0, 140.0),
            side,
        ));
    }
    let clear = [
        (tile("#0A84FF", 0.55), "gauge", "#ffffff", 1.0),
        (tile("#E5484D", 0.3), "copy", "#ffffff", 1.0),
        (String::new(), "mouse", "#0A84FF", 0.5),
        (String::new(), "layout-grid", "#30D158", 0.7),
        (
            r##"<circle cx="128" cy="128" r="118" fill="#BF5AF2" fill-opacity="0.7"/>"##.to_owned(),
            "disc-3",
            "#ffffff",
            0.8,
        ),
        (
            glossy("#5AC8FA80", "#007AFF40"),
            "square-stack",
            "#ffffff",
            1.0,
        ),
    ];
    for (under, glyph, colour, opacity) in clear {
        out.push((
            format!("see-through {glyph}"),
            picture(&under, glyph, colour, opacity, 140.0),
            256,
        ));
    }
    for glyph in [
        "gamepad-2",
        "settings",
        "headphones",
        "mic",
        "monitor",
        "memory-stick",
    ] {
        out.push((
            format!("white {glyph}"),
            picture("", glyph, "#ffffff", 1.0, 230.0),
            256,
        ));
    }
    for glyph in ["search", "bell", "play", "palette", "keyboard", "wrench"] {
        out.push((
            format!("dark {glyph}"),
            picture("", glyph, "#1A1A1A", 1.0, 230.0),
            256,
        ));
    }
    out.push((
        "picture wide".to_owned(),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#FF9F0A"/><stop offset="1" stop-color="#5E5CE6"/></linearGradient></defs><rect width="300" height="200" fill="url(#s)"/><circle cx="210" cy="80" r="40" fill="#FFD60A"/><path d="M0 200 L90 110 L150 160 L210 120 L300 200 Z" fill="#1C1C1E"/></svg>"##.to_owned(),
        300,
    ));
    out.push((
        "picture square".to_owned(),
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256"><rect width="256" height="256" fill="#0B1E3D"/><circle cx="128" cy="128" r="80" fill="none" stroke="#9FD0FF" stroke-width="24"/><rect x="0" y="200" width="256" height="56" fill="#30D158"/></svg>"##.to_owned(),
        256,
    ));
    assert_eq!(out.len(), 40);
    out
}

/// The ten styles, one after another.
fn styles() -> [Style; 10] {
    let white = GlyphColour::Mono([255, 255, 255]);
    [
        Style::default(),
        Style {
            plate: Plate::Squircle,
            fill: Fill::Solid([0x0A, 0x84, 0xFF]),
            scale: 0.6,
            colour: white,
            ..Style::default()
        },
        Style {
            plate: Plate::Rounded,
            fill: Fill::Gradient([0x5E, 0x5C, 0xE6], [0xBF, 0x5A, 0xF2]),
            scale: 0.62,
            ..Style::default()
        },
        Style {
            plate: Plate::Circle,
            fill: Fill::Glass(Glass::Frosted),
            scale: 0.58,
            colour: white,
            ..Style::default()
        },
        Style {
            plate: Plate::Hex,
            fill: Fill::Auto,
            scale: 0.6,
            ..Style::default()
        },
        Style {
            plate: Plate::Radius(0.12),
            fill: Fill::Glass(Glass::Clear),
            border: Some(Border {
                width: 0.02,
                colour: [255, 255, 255, 100],
            }),
            scale: 0.6,
            colour: white,
            ..Style::default()
        },
        Style {
            plate: Plate::Squircle,
            fill: Fill::Glass(Glass::Smoked),
            shadow: 0.6,
            scale: 0.62,
            ..Style::default()
        },
        Style {
            plate: Plate::Rounded,
            fill: Fill::Glass(Glass::Liquid),
            scale: 0.6,
            colour: GlyphColour::Duotone([0x0B, 0x1E, 0x3D], [0x9F, 0xD0, 0xFF]),
            ..Style::default()
        },
        Style {
            plate: Plate::Squircle,
            fill: Fill::Glass(Glass::Satin),
            rotation: 12.0,
            offset: [0.02, -0.02],
            scale: 0.6,
            colour: white,
            ..Style::default()
        },
        Style {
            scale: 0.8,
            rotation: -8.0,
            colour: GlyphColour::Mono([0x30, 0xD1, 0x58]),
            ..Style::default()
        },
    ]
}

/// Each source set by its style, at every size the `.ico` holds; made
/// once for both tests.
fn made() -> &'static [(String, Vec<Canvas>)] {
    static MADE: std::sync::OnceLock<Vec<(String, Vec<Canvas>)>> = std::sync::OnceLock::new();
    MADE.get_or_init(make)
}

fn make() -> Vec<(String, Vec<Canvas>)> {
    let styles = styles();
    sources()
        .into_iter()
        .enumerate()
        .map(|(i, (name, svg, side))| {
            let source = icon_art::svg(&svg, side).unwrap_or_else(|| panic!("{name} draws"));
            let style = styles[i % styles.len()];
            let master = icon_art::style::render(&icon_art::master(&source), &style, MASTER);
            (name, ico::ladder(&master))
        })
        .collect()
}

/// The sheet: a row of sizes for each icon, four icons to a row.
fn sheet(made: &[(String, Vec<Canvas>)]) -> image::RgbaImage {
    let cell_w: u32 = SHOWN.iter().sum::<u32>() + GAP * (SHOWN.len() as u32 - 1);
    let cell_h = SHOWN[0];
    let rows = (made.len() as u32).div_ceil(COLUMNS);
    let mut out =
        image::RgbaImage::new(COLUMNS * (cell_w + GAP) + GAP, rows * (cell_h + GAP) + GAP);
    for (i, (_, sizes)) in made.iter().enumerate() {
        let (col, row) = (i as u32 % COLUMNS, i as u32 / COLUMNS);
        let mut x = GAP + col * (cell_w + GAP);
        let y = GAP + row * (cell_h + GAP);
        for want in SHOWN {
            let c = sizes.iter().find(|c| c.width == want).unwrap();
            let rgba = image::RgbaImage::from_raw(c.width, c.height, c.to_rgba8()).unwrap();
            image::imageops::replace(
                &mut out,
                &rgba,
                i64::from(x),
                i64::from(y + (cell_h - want) / 2),
            );
            x += want + GAP;
        }
    }
    out
}

#[test]
fn forty_icons_look_as_their_golden_picture() {
    let shot = sheet(made());
    if std::env::var("VANTA_GOLDEN").is_ok_and(|v| v == "write") {
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        use image::ImageEncoder;
        let file = std::io::BufWriter::new(std::fs::File::create(GOLDEN).unwrap());
        PngEncoder::new_with_quality(file, CompressionType::Best, FilterType::Adaptive)
            .write_image(
                shot.as_raw(),
                shot.width(),
                shot.height(),
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        return;
    }
    let golden = image::open(GOLDEN).expect("the golden picture").to_rgba8();
    assert_eq!(golden.dimensions(), shot.dimensions());
    let off = shot
        .pixels()
        .zip(golden.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
        .count();
    let share = off as f64 / f64::from(shot.width() * shot.height());
    if share > 0.002 {
        let seen = std::env::temp_dir().join("vanta-golden-icons.png");
        shot.save(&seen).unwrap();
        panic!(
            "{:.3} % of the sheet differs (seen: {})",
            share * 100.0,
            seen.display()
        );
    }
}

#[test]
fn windows_reads_each_size_of_the_icon_as_written() {
    let dir = std::env::temp_dir();
    for (name, sizes) in made().iter().step_by(7) {
        let path = dir.join(format!(
            "vanta-icon-art-{}-{}.ico",
            std::process::id(),
            name.replace(' ', "-")
        ));
        std::fs::write(&path, ico::ico(sizes)).unwrap();
        for c in sizes
            .iter()
            .filter(|c| [16, 32, 48, 256].contains(&c.width))
        {
            let read = vanta_shell::icons::load_icon_at(path.to_str().unwrap(), 0, c.width)
                .unwrap_or_else(|e| panic!("{name} at {}: {e}", c.width));
            assert_eq!((read.width, read.height), (c.width, c.height), "{name}");
            assert!(
                !vanta_shell::icons::is_blank_page(&read),
                "{name} at {}",
                c.width
            );
            // Ours, premultiplied as Windows gives it.
            let rgba = c.to_rgba8();
            let worst = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .zip(read.bgra.as_chunks::<4>().0)
                .map(|(o, w)| {
                    let a = u16::from(o[3]);
                    let pre = |v: u8| ((u16::from(v) * a + 127) / 255) as u8;
                    [
                        pre(o[2]).abs_diff(w[0]),
                        pre(o[1]).abs_diff(w[1]),
                        pre(o[0]).abs_diff(w[2]),
                        o[3].abs_diff(w[3]),
                    ]
                    .into_iter()
                    .max()
                    .unwrap()
                })
                .max()
                .unwrap();
            assert!(worst <= 2, "{name} at {}: off by {worst}", c.width);
        }
        let _ = std::fs::remove_file(&path);
    }
}

const LOOKS_GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/looks.png");

/// The looks of `07` P1.6 (each a row: Original, Dark, Light, Clear
/// glass, Smoked glass, Tinted as it starts and a light red one) on the
/// page's eight sample apps and seven of the sources above, 64 pixels,
/// on the dark desktop.
fn looks_sheet() -> image::RgbaImage {
    use vanta::icon_art::looks;
    use vanta_core::app_look::{AppLook, Look, Tint};
    const SIDE: u32 = 64;
    let mut icons: Vec<Canvas> = (0..looks::SAMPLES.len())
        .map(|i| looks::sample(i, 256).unwrap())
        .collect();
    let all = sources();
    for kind in ["glossy", "tiny", "see-through", "white", "dark"] {
        let (_, svg, side) = all.iter().find(|(n, _, _)| n.starts_with(kind)).unwrap();
        icons.push(icon_art::svg(svg, *side).unwrap());
    }
    for (_, svg, side) in &all[all.len() - 2..] {
        icons.push(icon_art::svg(svg, *side).unwrap());
    }
    let tint = Tint::default();
    let rows = [
        AppLook::default(),
        AppLook {
            look: Look::Dark,
            tint,
        },
        AppLook {
            look: Look::Light,
            tint,
        },
        AppLook {
            look: Look::Clear,
            tint,
        },
        AppLook {
            look: Look::Smoked,
            tint,
        },
        AppLook {
            look: Look::Tinted,
            tint,
        },
        AppLook {
            look: Look::Tinted,
            tint: Tint {
                hue: 0.0,
                strength: 1.0,
                brightness: 0.85,
            },
        },
    ];
    let step = SIDE + GAP;
    let (w, h) = (
        icons.len() as u32 * step + GAP,
        rows.len() as u32 * step + GAP,
    );
    let mut sheet =
        Canvas::from_rgba8(w, h, &[0x20, 0x20, 0x20, 0xFF].repeat((w * h) as usize)).unwrap();
    for (r, look) in rows.iter().enumerate() {
        for (c, icon) in icons.iter().enumerate() {
            let drawn = looks::draw(icon, *look, true, SIDE)
                .unwrap_or_else(|| icon.fitted(SIDE).resized(SIDE, SIDE));
            sheet.place(
                &drawn,
                (GAP + c as u32 * step) as i32,
                (GAP + r as u32 * step) as i32,
            );
        }
    }
    image::RgbaImage::from_raw(w, h, sheet.to_rgba8()).unwrap()
}

#[test]
fn the_looks_look_as_their_golden_picture() {
    let shot = looks_sheet();
    if std::env::var("VANTA_GOLDEN").is_ok_and(|v| v == "write") {
        shot.save(LOOKS_GOLDEN).unwrap();
        return;
    }
    let golden = image::open(LOOKS_GOLDEN)
        .expect("the golden picture")
        .to_rgba8();
    assert_eq!(golden.dimensions(), shot.dimensions());
    let off = shot
        .pixels()
        .zip(golden.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0.iter()).any(|(x, y)| x.abs_diff(*y) > 2))
        .count();
    let share = off as f64 / f64::from(shot.width() * shot.height());
    if share > 0.002 {
        let seen = std::env::temp_dir().join("vanta-golden-looks.png");
        shot.save(&seen).unwrap();
        panic!(
            "{:.3} % of the sheet differs (seen: {})",
            share * 100.0,
            seen.display()
        );
    }
}
