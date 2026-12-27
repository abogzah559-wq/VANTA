//! `cargo xtask icon`: VANTA's icons, drawn from the eagle mark.
//!
//! `assets/brand/eagle.svg` holds the mark's outline, traced once from the
//! 0.1.0 artwork with `cargo xtask icon --trace <png>`. From it the
//! command draws:
//! - the app icon in three colours (violet, the default, as
//!   `assets/icon.ico`, `icon-256.png` and `icon-512.png`; ember and crimson
//!   in `assets/brand/`): the white mark on a dark field crossed by one
//!   ribbon of light, with a little grain, in a squircle. At 16–32 px it is
//!   the mark alone on a flat dark squircle, each size with its own scale
//!   and offset so the mark sits on whole pixels (`--tune` finds them);
//! - the tray icons (`assets/brand/tray-*.ico`, 16–48 px): the mark alone,
//!   white for a dark taskbar and black for a light one, plain or with a
//!   status dot for recording (red) and instant replay (green).

use std::path::Path;

use tiny_skia::{
    FillRule, Mask, Paint, Path as SkPath, PathBuilder, Pixmap, PremultipliedColorU8, Transform,
};

/// The mark's outline, in a 512 × 512 box.
const EAGLE: &str = "assets/brand/eagle.svg";
const BOX: f32 = 512.0;

/// The sizes in an `.ico`.
const ICO_SIZES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];
/// The sizes of a tray icon: 16 px at 100 % to 300 % scale.
const TRAY_SIZES: [u32; 6] = [16, 20, 24, 32, 40, 48];

/// A colour of the light sweep.
struct Sweep {
    name: &'static str,
    light: [f32; 3],
}

const VIOLET: Sweep = Sweep {
    name: "violet",
    light: rgb(0x7C, 0x6C, 0xFF),
};
const EMBER: Sweep = Sweep {
    name: "ember",
    light: rgb(0xFF, 0x7A, 0x2E),
};
const CRIMSON: Sweep = Sweep {
    name: "crimson",
    light: rgb(0xE5, 0x24, 0x4A),
};

/// The field behind the light (`bg.base`) and the flat tile of the small
/// sizes (`bg.overlay`).
const FIELD: [f32; 3] = rgb(0x0A, 0x0A, 0x0B);
const FLAT_TILE: [f32; 3] = rgb(0x17, 0x17, 0x1A);
/// The mark, and the tray mark for a light taskbar (`text.primary`, light).
const WHITE: [f32; 3] = rgb(0xFF, 0xFF, 0xFF);
const BLACK: [f32; 3] = rgb(0x0B, 0x0B, 0x0C);
/// Status dots: `danger` and `ok` of the colour tokens.
const RECORDING: [f32; 3] = rgb(0xF2, 0x55, 0x5A);
const REPLAY: [f32; 3] = rgb(0x3D, 0xD6, 0x8C);

const fn rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

pub fn task_icon(args: &[String]) -> Result<(), String> {
    let root = crate::project_root();
    if let [flag, png] = args {
        if flag == "--trace" {
            return trace_to_svg(Path::new(png), &root.join(EAGLE));
        }
    }
    let svg = std::fs::read_to_string(root.join(EAGLE)).map_err(|e| format!("{EAGLE}: {e}"))?;
    let mark = mark_path(&svg)?;
    match args {
        [] => {}
        [flag] if flag == "--tune" => return tune(&mark),
        _ => {
            return Err(
                "icon: `cargo xtask icon`, `cargo xtask icon --tune` or `cargo xtask icon --trace <png>`"
                    .into(),
            )
        }
    }
    let assets = root.join("assets");
    let brand = assets.join("brand");

    write(&assets.join("icon.ico"), &app_ico(&mark, &VIOLET)?)?;
    for size in [256, 512] {
        let png = app_icon(&mark, &VIOLET, size)?;
        write(&assets.join(format!("icon-{size}.png")), &encode(&png)?)?;
    }
    write(
        &brand.join("icon-1024.png"),
        &encode(&app_icon(&mark, &VIOLET, 1024)?)?,
    )?;
    for sweep in [&EMBER, &CRIMSON] {
        write(
            &brand.join(format!("icon-{}.ico", sweep.name)),
            &app_ico(&mark, sweep)?,
        )?;
        write(
            &brand.join(format!("icon-{}-256.png", sweep.name)),
            &encode(&app_icon(&mark, sweep, 256)?)?,
        )?;
    }
    // White for a dark taskbar, black for a light one.
    for (ink, colour) in [("white", WHITE), ("black", BLACK)] {
        for (state, dot) in [
            ("", None),
            ("-recording", Some(RECORDING)),
            ("-replay", Some(REPLAY)),
        ] {
            let images = TRAY_SIZES
                .iter()
                .map(|&size| Ok((size, tray(&mark, size, colour, dot)?)))
                .collect::<Result<Vec<_>, String>>()?;
            write(
                &brand.join(format!("tray-{ink}{state}.ico")),
                &ico(&images)?,
            )?;
        }
    }
    Ok(())
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

fn encode(p: &Pixmap) -> Result<Vec<u8>, String> {
    p.encode_png().map_err(|e| e.to_string())
}

// ── The mark ────────────────────────────────────────────────────────────

/// The closed outlines of an SVG path made of `M`, `L` and `Z`.
fn outlines(svg: &str) -> Result<Vec<Vec<(f32, f32)>>, String> {
    let d = svg
        .split_once(" d=\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(d, _)| d)
        .ok_or("no path in the mark's SVG")?;
    let mut loops: Vec<Vec<(f32, f32)>> = Vec::new();
    let mut numbers = Vec::new();
    let flush = |numbers: &mut Vec<f32>, loops: &mut Vec<Vec<(f32, f32)>>| {
        if let Some(current) = loops.last_mut() {
            current.extend(numbers.as_chunks::<2>().0.iter().map(|c| (c[0], c[1])));
        }
        numbers.clear();
    };
    for token in d.split([' ', ',']).filter(|t| !t.is_empty()) {
        match token {
            "M" => {
                flush(&mut numbers, &mut loops);
                loops.push(Vec::new());
            }
            "L" | "Z" => flush(&mut numbers, &mut loops),
            n => numbers.push(n.parse().map_err(|_| format!("not a number: {n}"))?),
        }
    }
    flush(&mut numbers, &mut loops);
    loops.retain(|l| l.len() >= 3);
    if loops.is_empty() {
        return Err("the mark's SVG has no outline".into());
    }
    Ok(loops)
}

/// The mark as a path in its 512 box.
fn mark_path(svg: &str) -> Result<SkPath, String> {
    let mut pb = PathBuilder::new();
    for l in outlines(svg)? {
        pb.move_to(l[0].0, l[0].1);
        for p in &l[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
    }
    pb.finish().ok_or_else(|| "the mark is empty".into())
}

/// Where the mark goes: its bounds scaled to `height` of a `size` canvas and
/// centred, moved by `(dx, dy)` pixels.
fn place(mark: &SkPath, size: f32, height: f32, dx: f32, dy: f32) -> Transform {
    let b = mark.bounds();
    let scale = size * height / b.height();
    let x = (size - b.width() * scale) / 2.0 - b.left() * scale + dx;
    let y = (size - b.height() * scale) / 2.0 - b.top() * scale + dy;
    Transform::from_row(scale, 0.0, 0.0, scale, x, y)
}

fn ink(colour: [f32; 3]) -> Paint<'static> {
    let to = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    let mut paint = Paint::default();
    paint.set_color_rgba8(to(colour[0]), to(colour[1]), to(colour[2]), 255);
    paint.anti_alias = true;
    paint
}

// ── The app icon ────────────────────────────────────────────────────────

/// A squircle (superellipse, exponent 5) filling `size` less `inset`.
fn squircle(size: f32, inset: f32) -> Result<SkPath, String> {
    let r = size / 2.0 - inset;
    let c = size / 2.0;
    let mut pb = PathBuilder::new();
    let steps = 256;
    for i in 0..steps {
        let t = i as f32 / steps as f32 * std::f32::consts::TAU;
        let (s, k) = t.sin_cos();
        let x = c + r * k.signum() * k.abs().powf(2.0 / 5.0);
        let y = c + r * s.signum() * s.abs().powf(2.0 / 5.0);
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    pb.close();
    pb.finish().ok_or_else(|| "empty squircle".into())
}

/// The mark's height on the large icons, as a part of the tile.
const MARK_HEIGHT: f32 = 0.54;

/// The app icon at `size` px.
fn app_icon(mark: &SkPath, sweep: &Sweep, size: u32) -> Result<Pixmap, String> {
    let s = size as f32;
    let mut pm = Pixmap::new(size, size).ok_or("bad size")?;
    let fit = small_fit(size);
    let (height, dx, dy) = fit.unwrap_or((MARK_HEIGHT, 0.0, 0.0));
    let at = place(mark, s, height, dx, dy);
    // A soft shadow of the mark keeps its edge clear of the light.
    let mut shadow = Mask::new(size, size).ok_or("bad size")?;
    shadow.fill_path(mark, FillRule::EvenOdd, true, at);
    let shadow = blur(shadow.data(), size as usize, (s * 0.02).max(1.0) as usize);
    // The field, pixel by pixel, then cut to the squircle.
    let width = size as usize;
    for (i, px) in pm.pixels_mut().iter_mut().enumerate() {
        let (x, y) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
        let c = if fit.is_some() {
            FLAT_TILE
        } else {
            field(x / s, y / s, sweep, grain(i as u32), shadow[i])
        };
        *px = opaque(c);
    }
    let inset = if fit.is_some() { 0.0 } else { s * 0.03 };
    let mut tile = Mask::new(size, size).ok_or("bad size")?;
    tile.fill_path(
        &squircle(s, inset)?,
        FillRule::Winding,
        true,
        Transform::identity(),
    );
    pm.apply_mask(&tile);

    pm.fill_path(mark, &ink(WHITE), FillRule::EvenOdd, at, None);
    Ok(pm)
}

/// `mask` (`size` × `size`, 0–255) blurred: three box blurs of `radius`
/// across and down, as 0–1.
fn blur(mask: &[u8], size: usize, radius: usize) -> Vec<f32> {
    let mut a: Vec<f32> = mask.iter().map(|v| f32::from(*v) / 255.0).collect();
    let mut b = vec![0.0; a.len()];
    let pass = |from: &[f32], to: &mut [f32], step: usize, line: usize| {
        for l in 0..size {
            for i in 0..size {
                let lo = i.saturating_sub(radius);
                let hi = (i + radius).min(size - 1);
                let sum: f32 = (lo..=hi).map(|j| from[l * line + j * step]).sum();
                to[l * line + i * step] = sum / (2 * radius + 1) as f32;
            }
        }
    };
    for _ in 0..3 {
        pass(&a, &mut b, 1, size);
        pass(&b, &mut a, size, 1);
    }
    a
}

/// The fit of the small sizes: mark height (part of the tile) and offset in
/// pixels, tuned with `cargo xtask icon --tune` so the edges land on whole
/// pixels, then checked by eye.
fn small_fit(size: u32) -> Option<(f32, f32, f32)> {
    Some(match size {
        16 => (0.79, -0.5, 0.0),
        20 => (0.80, -0.125, -0.1875),
        24 => (0.78, -0.3125, 0.0625),
        32 => (0.70, 0.125, 0.4375),
        _ => return None,
    })
}

/// The field's colour at `(u, v)` (0–1, `v` down): near black, crossed by
/// one ribbon of light; `shade` (0–1) darkens it around the mark.
fn field(u: f32, v: f32, sweep: &Sweep, grain: f32, shade: f32) -> [f32; 3] {
    let (light, hot) = ribbon(u, v);
    let vignette = (1.0 - 0.5 * ((u - 0.5).powi(2) + (v - 0.5).powi(2))) * (1.0 - 0.6 * shade);
    std::array::from_fn(|k| {
        let base = FIELD[k] + (sweep.light[k] - FIELD[k]) * light.min(1.0);
        let lit = base + (1.0 - base) * hot.min(1.0);
        (lit * vignette + grain).clamp(0.0, 1.0)
    })
}

/// The ribbon: it folds across the field from the left to the right, its
/// bright side turning over once along the way. Gives the light (0–1) and
/// the white of its sharp fold (0–1) at `(u, v)`.
fn ribbon(u: f32, v: f32) -> (f32, f32) {
    const STEPS: usize = 48;
    let centre = |s: f32| {
        (
            -0.12 + 1.24 * s,
            0.14 + 0.78 * s + 0.15 * (s * std::f32::consts::TAU * 0.85).sin(),
        )
    };
    // The nearest point of the centre line: along (s) and across (signed).
    let mut best = (f32::MAX, 0.0, 0.0);
    let mut a = centre(0.0);
    for i in 0..STEPS {
        let b = centre((i + 1) as f32 / STEPS as f32);
        let (ex, ey) = (b.0 - a.0, b.1 - a.1);
        let len2 = ex * ex + ey * ey;
        let t = (((u - a.0) * ex + (v - a.1) * ey) / len2).clamp(0.0, 1.0);
        let (px, py) = (u - (a.0 + ex * t), v - (a.1 + ey * t));
        let dist = (px * px + py * py).sqrt();
        if dist < best.0 {
            let side = (ex * py - ey * px).signum();
            best = (dist, (i as f32 + t) / STEPS as f32, side * dist);
        }
        a = b;
    }
    let (dist, s, across) = best;
    let w = 0.07 + 0.07 * (s * std::f32::consts::PI).sin();
    let x = across / w;
    let turn = 0.75 * (s * std::f32::consts::PI * 1.7).cos();
    let cover = smoothstep(1.0, 0.94, x.abs());
    let shade = 0.30 + 0.70 * (-((x - turn) / 0.45).powi(2)).exp();
    let spec = (-((x - turn) / 0.10).powi(2)).exp();
    let halo = (-(dist - w).max(0.0) / 0.03).exp() * 0.2;
    let along = smoothstep(0.02, 0.30, s) * (1.0 - smoothstep(0.78, 1.0, s));
    (
        (cover * shade + (1.0 - cover) * halo) * along,
        cover * spec * 0.55 * along,
    )
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A little noise, the same on every run: ±1.2 %.
fn grain(i: u32) -> f32 {
    let mut h = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0 * 0.024 - 0.012
}

fn opaque(c: [f32; 3]) -> PremultipliedColorU8 {
    let to = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
    PremultipliedColorU8::from_rgba(to(c[0]), to(c[1]), to(c[2]), 255).expect("opaque")
}

// ── The tray icon ───────────────────────────────────────────────────────

/// The mark alone at `size` px in `colour`, with a status dot in the lower
/// right when `dot` has a colour: 2 px across at 16 px (an eighth of the
/// icon), with a clear ring of half that around it.
fn tray(
    mark: &SkPath,
    size: u32,
    colour: [f32; 3],
    dot: Option<[f32; 3]>,
) -> Result<Pixmap, String> {
    let s = size as f32;
    let mut pm = Pixmap::new(size, size).ok_or("bad size")?;
    let (height, dx, dy) = tray_fit(size);
    pm.fill_path(
        mark,
        &ink(colour),
        FillRule::EvenOdd,
        place(mark, s, height, dx, dy),
        None,
    );
    if let Some(dot) = dot {
        let r = s / 16.0;
        let (cx, cy) = (s - r, s - r);
        let ring = PathBuilder::from_circle(cx, cy, r * 2.0).ok_or("dot")?;
        let clear = Paint {
            blend_mode: tiny_skia::BlendMode::Clear,
            anti_alias: true,
            ..Paint::default()
        };
        pm.fill_path(
            &ring,
            &clear,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
        let circle = PathBuilder::from_circle(cx, cy, r).ok_or("dot")?;
        pm.fill_path(
            &circle,
            &ink(dot),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    Ok(pm)
}

/// The tray mark's height and offset per size, like [`small_fit`].
fn tray_fit(size: u32) -> (f32, f32, f32) {
    match size {
        16 => (0.96, 0.125, -0.5),
        20 => (0.95, -0.4375, 0.125),
        24 => (0.94, 0.1875, -0.5),
        32 => (0.96, 0.125, 0.4375),
        _ => (0.94, 0.0, 0.0),
    }
}

// ── Tuning the small sizes ──────────────────────────────────────────────

/// Prints, for each small size, the height and offset near the current ones
/// that leave the fewest half-covered pixels on the mark's edge.
fn tune(mark: &SkPath) -> Result<(), String> {
    for (what, sizes) in [
        ("app", &[16u32, 20, 24, 32][..]),
        ("tray", &TRAY_SIZES[..4]),
    ] {
        for &size in sizes {
            let (height, _, _) = if what == "app" {
                small_fit(size).ok_or("no fit")?
            } else {
                tray_fit(size)
            };
            let mut best = (f32::MIN, height, 0.0, 0.0);
            for dh in [-0.02f32, -0.01, 0.0, 0.01, 0.02] {
                for i in 0..16 {
                    for j in 0..16 {
                        let (dx, dy) = (i as f32 / 16.0 - 0.5, j as f32 / 16.0 - 0.5);
                        let score = crispness(mark, size, height + dh, dx, dy)?;
                        if score > best.0 {
                            best = (score, height + dh, dx, dy);
                        }
                    }
                }
            }
            let now = crispness(mark, size, height, 0.0, 0.0)?;
            println!(
                "{what} {size:>2} px: ({:.2}, {:.4}, {:.4})  crispness {now:.3} -> {:.3}",
                best.1, best.2, best.3, best.0
            );
        }
    }
    Ok(())
}

/// How crisp the mark's edge is at this fit: the mean of |2a - 1| over the
/// pixels it touches (1 when every pixel is fully in or out).
fn crispness(mark: &SkPath, size: u32, height: f32, dx: f32, dy: f32) -> Result<f32, String> {
    let s = size as f32;
    let mut m = Mask::new(size, size).ok_or("bad size")?;
    m.fill_path(
        mark,
        FillRule::EvenOdd,
        true,
        place(mark, s, height, dx, dy),
    );
    let touched: Vec<f32> = m
        .data()
        .iter()
        .filter(|a| **a > 0)
        .map(|a| (f32::from(*a) / 255.0 * 2.0 - 1.0).abs())
        .collect();
    Ok(touched.iter().sum::<f32>() / touched.len().max(1) as f32)
}

// ── .ico ────────────────────────────────────────────────────────────────

/// The app icon's `.ico`: every size of [`ICO_SIZES`].
fn app_ico(mark: &SkPath, sweep: &Sweep) -> Result<Vec<u8>, String> {
    let images = ICO_SIZES
        .iter()
        .map(|&size| Ok((size, app_icon(mark, sweep, size)?)))
        .collect::<Result<Vec<_>, String>>()?;
    ico(&images)
}

/// An `.ico` of these images: 256 px as PNG, the others as 32-bit bitmaps.
fn ico(images: &[(u32, Pixmap)]) -> Result<Vec<u8>, String> {
    let mut encoded = Vec::new();
    for (size, pm) in images {
        encoded.push((*size, if *size >= 256 { encode(pm)? } else { dib(pm) }));
    }
    let mut out = Vec::new();
    out.extend_from_slice(&[0, 0, 1, 0]);
    out.extend_from_slice(&(encoded.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * encoded.len() as u32;
    for (size, data) in &encoded {
        let side = if *size >= 256 { 0 } else { *size as u8 };
        out.extend_from_slice(&[side, side, 0, 0]);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &encoded {
        out.extend_from_slice(data);
    }
    Ok(out)
}

/// A bitmap for an `.ico`: header, BGRA rows bottom-up (straight alpha), and
/// the 1-bit mask (set where the pixel is fully transparent).
fn dib(pm: &Pixmap) -> Vec<u8> {
    let (w, h) = (pm.width(), pm.height());
    let mut out = Vec::new();
    for v in [40u32, w, h * 2] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    let mask_row = w.div_ceil(32) * 4;
    let image = w * h * 4 + mask_row * h;
    for v in [0u32, image, 0, 0, 0, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for y in (0..h).rev() {
        for x in 0..w {
            let c = pm.pixel(x, y).expect("in the pixmap").demultiply();
            out.extend_from_slice(&[c.blue(), c.green(), c.red(), c.alpha()]);
        }
    }
    for y in (0..h).rev() {
        let mut row = vec![0u8; mask_row as usize];
        for x in 0..w {
            if pm.pixel(x, y).is_some_and(|c| c.alpha() == 0) {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

// ── Tracing the 0.1.0 artwork ───────────────────────────────────────────

/// Traces the light mark of `png` (a dark tile with a light mark) into the
/// outline SVG: marching squares at the middle of the mark's edge, then
/// points closer than 0.1 px to the line through their neighbours dropped.
fn trace_to_svg(png: &Path, to: &Path) -> Result<(), String> {
    let bytes = std::fs::read(png).map_err(|e| format!("{}: {e}", png.display()))?;
    let pm = Pixmap::decode_png(&bytes).map_err(|e| format!("{}: {e}", png.display()))?;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    if (w, h) != (BOX as usize, BOX as usize) {
        return Err(format!("{}: needs {BOX}×{BOX} px", png.display()));
    }
    // How much of the mark each pixel is: 0 at the tile's brightness
    // (luminance ≤ 48), 1 at the mark's darkest grey (≥ 112).
    let mut value = vec![0f32; (w + 2) * (h + 2)];
    for y in 0..h {
        for x in 0..w {
            let c = pm
                .pixel(x as u32, y as u32)
                .expect("in the pixmap")
                .demultiply();
            let lum = 0.299 * c.red() as f32 + 0.587 * c.green() as f32 + 0.114 * c.blue() as f32;
            let a = c.alpha() as f32 / 255.0;
            value[(y + 1) * (w + 2) + x + 1] = ((lum - 48.0) / 64.0).clamp(0.0, 1.0) * a;
        }
    }
    // Pixel centres sit at +0.5; the padding moved everything by 1.
    let loops: Vec<Vec<(f32, f32)>> = march(&value, w + 2, h + 2, 0.5)
        .into_iter()
        .map(|l| l.iter().map(|(x, y)| (x - 0.5, y - 0.5)).collect())
        .collect();
    // The mark is the largest outline and what lies inside it (its holes);
    // light edges of the old tile outside it are left out.
    let largest = loops
        .iter()
        .max_by(|a, b| area(a).abs().total_cmp(&area(b).abs()))
        .ok_or("no mark found")?
        .clone();
    let mut d = String::new();
    let mut kept = 0;
    for pts in loops {
        if area(&pts).abs() < 4.0 || (pts != largest && !inside(&largest, pts[0])) {
            continue;
        }
        let pts = simplify(&pts, 0.1);
        kept += 1;
        d.push('M');
        for (i, (x, y)) in pts.iter().enumerate() {
            if i == 1 {
                d.push_str(" L");
            }
            d.push_str(&format!(" {x:.2},{y:.2}"));
        }
        d.push_str(" Z ");
    }
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {BOX} {BOX}\">\n\
         <path fill=\"#fff\" fill-rule=\"evenodd\" d=\"{}\"/>\n</svg>\n",
        d.trim_end()
    );
    // The outline must cover the pixels of the source mark (inside the
    // largest outline).
    let mark = mark_path(&svg)?;
    let mut drawn = Mask::new(BOX as u32, BOX as u32).ok_or("bad size")?;
    drawn.fill_path(&mark, FillRule::EvenOdd, false, Transform::identity());
    let mut source = 0;
    let mut differ = 0;
    for y in 0..h {
        for x in 0..w {
            let centre = (x as f32 + 0.5, y as f32 + 0.5);
            let mark = value[(y + 1) * (w + 2) + x + 1] >= 0.5 && inside(&largest, centre);
            source += usize::from(mark);
            differ += usize::from(mark != (drawn.data()[y * w + x] > 127));
        }
    }
    write(to, svg.as_bytes())?;
    println!(
        "{kept} outline(s); {differ} of the mark's {source} px differ ({:.2} %)",
        differ as f32 * 100.0 / source.max(1) as f32
    );
    Ok(())
}

/// Closed contours of `value` (`w` × `h`, row by row, zero on the border)
/// at `level`, in grid coordinates.
fn march(value: &[f32], w: usize, h: usize, level: f32) -> Vec<Vec<(f32, f32)>> {
    use std::collections::HashMap;
    let at = |x: usize, y: usize| value[y * w + x];
    // An edge crossing is named by its edge: (x, y, 0) from (x, y) to the
    // right, (x, y, 1) from (x, y) down.
    type Edge = (usize, usize, u8);
    let point = |e: Edge| -> (f32, f32) {
        let (x, y, dir) = e;
        let (x2, y2) = if dir == 0 { (x + 1, y) } else { (x, y + 1) };
        let (a, b) = (at(x, y), at(x2, y2));
        let t = if (b - a).abs() < 1e-6 {
            0.5
        } else {
            (level - a) / (b - a)
        };
        (
            x as f32 + (x2 - x) as f32 * t,
            y as f32 + (y2 - y) as f32 * t,
        )
    };
    let mut next: HashMap<Edge, Edge> = HashMap::new();
    for y in 0..h - 1 {
        for x in 0..w - 1 {
            let inside = |x, y| at(x, y) >= level;
            let (tl, tr, br, bl) = (
                inside(x, y),
                inside(x + 1, y),
                inside(x + 1, y + 1),
                inside(x, y + 1),
            );
            let top = (x, y, 0);
            let right = (x + 1, y, 1);
            let bottom = (x, y + 1, 0);
            let left = (x, y, 1);
            let case =
                (u8::from(tl) << 3) | (u8::from(tr) << 2) | (u8::from(br) << 1) | u8::from(bl);
            // Segments go with the inside on their left, so each loop has
            // one direction and every edge is entered once.
            let centre = (at(x, y) + at(x + 1, y) + at(x + 1, y + 1) + at(x, y + 1)) / 4.0;
            let segs: &[(Edge, Edge)] = match case {
                0 | 15 => &[],
                1 => &[(left, bottom)],
                2 => &[(bottom, right)],
                3 => &[(left, right)],
                4 => &[(right, top)],
                5 if centre >= level => &[(left, top), (right, bottom)],
                5 => &[(left, bottom), (right, top)],
                6 => &[(bottom, top)],
                7 => &[(left, top)],
                8 => &[(top, left)],
                9 => &[(top, bottom)],
                10 if centre >= level => &[(top, right), (bottom, left)],
                10 => &[(top, left), (bottom, right)],
                11 => &[(top, right)],
                12 => &[(right, left)],
                13 => &[(right, bottom)],
                14 => &[(bottom, left)],
                _ => unreachable!(),
            };
            for (a, b) in segs {
                next.insert(*a, *b);
            }
        }
    }
    let mut loops = Vec::new();
    while let Some(&start) = next.keys().next() {
        let mut l = Vec::new();
        let mut e = start;
        while let Some(n) = next.remove(&e) {
            l.push(point(e));
            e = n;
        }
        if l.len() >= 3 {
            loops.push(l);
        }
    }
    loops
}

/// Whether `p` is inside the closed outline `pts` (even-odd).
fn inside(pts: &[(f32, f32)], p: (f32, f32)) -> bool {
    let mut odd = false;
    let mut j = pts.len() - 1;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[j]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            odd = !odd;
        }
        j = i;
    }
    odd
}

/// Twice the signed area of a closed outline.
fn area(pts: &[(f32, f32)]) -> f32 {
    let n = pts.len();
    (0..n)
        .map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum()
}

/// A closed outline without the points that are within `eps` of the line
/// through the points kept around them (Ramer–Douglas–Peucker).
fn simplify(pts: &[(f32, f32)], eps: f32) -> Vec<(f32, f32)> {
    fn rdp(pts: &[(f32, f32)], eps: f32, out: &mut Vec<(f32, f32)>) {
        let (a, b) = (pts[0], pts[pts.len() - 1]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (far, dist) = pts[1..pts.len() - 1]
            .iter()
            .enumerate()
            .map(|(i, p)| (i + 1, ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len))
            .fold((0, 0.0), |m, x| if x.1 > m.1 { x } else { m });
        if dist > eps {
            rdp(&pts[..=far], eps, out);
            out.pop();
            rdp(&pts[far..], eps, out);
        } else {
            out.push(a);
            out.push(b);
        }
    }
    if pts.len() < 4 {
        return pts.to_vec();
    }
    // Split at the point farthest from the first, so both halves are open.
    let far = (1..pts.len())
        .max_by(|&i, &j| {
            let d = |k: usize| (pts[k].0 - pts[0].0).powi(2) + (pts[k].1 - pts[0].1).powi(2);
            d(i).total_cmp(&d(j))
        })
        .unwrap_or(1);
    let mut out = Vec::new();
    rdp(&pts[..=far], eps, &mut out);
    out.pop();
    let mut second: Vec<(f32, f32)> = pts[far..].to_vec();
    second.push(pts[0]);
    rdp(&second, eps, &mut out);
    out.pop();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_is_traced_as_one_outline() {
        // A 4 × 4 block of ones in an 8 × 8 grid of zeros.
        let mut v = vec![0f32; 64];
        for y in 2..6 {
            for x in 2..6 {
                v[y * 8 + x] = 1.0;
            }
        }
        let loops = march(&v, 8, 8, 0.5);
        assert_eq!(loops.len(), 1);
        // The 4 × 4 square between the half-way lines, less four corner
        // triangles of 0.125.
        let a = area(&loops[0]).abs() / 2.0;
        assert!((a - 15.5).abs() < 1e-3, "area {a}");
    }

    #[test]
    fn a_hole_is_its_own_outline() {
        let mut v = vec![0f32; 100];
        for y in 2..8 {
            for x in 2..8 {
                v[y * 10 + x] = 1.0;
            }
        }
        v[4 * 10 + 4] = 0.0;
        v[4 * 10 + 5] = 0.0;
        assert_eq!(march(&v, 10, 10, 0.5).len(), 2);
    }

    #[test]
    fn points_inside_an_outline_are_found() {
        let square = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        assert!(inside(&square, (2.0, 2.0)));
        assert!(!inside(&square, (5.0, 2.0)));
        assert!(!inside(&square, (2.0, -1.0)));
    }

    #[test]
    fn straight_runs_lose_their_middle_points() {
        let square: Vec<(f32, f32)> = (0..10)
            .map(|i| (i as f32, 0.0))
            .chain((0..10).map(|i| (10.0, i as f32)))
            .chain((0..10).map(|i| (10.0 - i as f32, 10.0)))
            .chain((0..10).map(|i| (0.0, 10.0 - i as f32)))
            .collect();
        let s = simplify(&square, 0.1);
        assert_eq!(s.len(), 4, "{s:?}");
        assert!((area(&s).abs() - area(&square).abs()).abs() < 1e-3);
    }

    #[test]
    fn the_outline_svg_reads_back() {
        let svg = "<svg><path d=\"M 0,0 L 4,0 4,4 0,4 Z M 1,1 L 2,1 2,2 Z\"/></svg>";
        let loops = outlines(svg).unwrap();
        assert_eq!(loops.len(), 2);
        assert_eq!(loops[0], [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)]);
    }

    #[test]
    fn an_ico_lists_every_size() {
        let svg = "<svg><path d=\"M 100,100 L 400,100 400,400 100,400 Z\"/></svg>";
        let mark = mark_path(svg).unwrap();
        let ico = app_ico(&mark, &VIOLET).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        assert_eq!(
            u16::from_le_bytes([ico[4], ico[5]]) as usize,
            ICO_SIZES.len()
        );
        // The last entry (256 px) is a PNG.
        let entry = 6 + 16 * (ICO_SIZES.len() - 1);
        let offset = u32::from_le_bytes(ico[entry + 12..entry + 16].try_into().unwrap()) as usize;
        assert_eq!(&ico[offset..offset + 4], b"\x89PNG");
    }
}
