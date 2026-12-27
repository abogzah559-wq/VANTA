use proptest::prelude::*;

use super::canvas::{linear_rgb, srgb8, straight, Canvas};
use super::colour::{contrast, luminance};
use super::plate::{Border, Fill, Glass, Plate, MARGIN};
use super::style::{needed_shift, render, GlyphColour, Style, MIN_CONTRAST};
use super::{ico, master, svg, MASTER};

/// A disc of `colour` on a `side`-pixel square, inside the margin.
fn disc(side: u32, colour: [u8; 3]) -> Canvas {
    let style = Style {
        plate: Plate::Circle,
        fill: Fill::Solid(colour),
        ..Style::default()
    };
    // A plate with no glyph is the plate alone.
    render(&Canvas::new(1, 1), &style, side)
}

/// A pixel's straight sRGB colour.
fn srgb(p: [f32; 4]) -> [u8; 3] {
    let c = straight(p);
    [srgb8(c[0]), srgb8(c[1]), srgb8(c[2])]
}

#[test]
fn white_on_clear_stays_white_to_its_edge_at_every_size() {
    let white = disc(MASTER, [255, 255, 255]);
    for small in ico::ladder(&white) {
        for &p in &small.px {
            if p[3] >= 4.0 / 255.0 {
                let c = srgb(p);
                assert!(
                    c.iter().all(|&v| v >= 250),
                    "{}: {c:?} at alpha {}",
                    small.width,
                    p[3]
                );
            }
        }
    }
}

#[test]
fn a_colour_keeps_its_hue_to_its_edge_at_every_size() {
    let red = [220, 40, 60];
    let plate = disc(MASTER, red);
    for small in ico::ladder(&plate) {
        for &p in &small.px {
            if p[3] >= 4.0 / 255.0 {
                let c = srgb(p);
                for k in 0..3 {
                    assert!(
                        c[k].abs_diff(red[k]) <= 3,
                        "{}: {c:?} at alpha {}",
                        small.width,
                        p[3]
                    );
                }
            }
        }
    }
}

#[test]
fn nothing_shows_past_an_edge() {
    let plate = disc(MASTER, [30, 30, 30]);
    for small in ico::ladder(&plate) {
        let side = small.width as f32;
        let radius = side * (0.5 - MARGIN);
        for y in 0..small.height {
            for x in 0..small.width {
                let d = (x as f32 + 0.5 - side / 2.0).hypot(y as f32 + 0.5 - side / 2.0) - radius;
                // As written to the file: at most 2 of 255, which no eye sees.
                if d >= 1.5 {
                    let a = (small.at(x, y)[3] * 255.0).round();
                    assert!(a <= 2.0, "{}: alpha {a} {d} px outside", small.width);
                }
            }
        }
    }
}

#[test]
fn an_ico_holds_every_size_as_bitmaps_and_the_largest_as_png() {
    let bytes = ico::ico(&ico::ladder(&disc(MASTER, [0, 120, 215])));
    let entries = ico::read(&bytes).expect("an icon file");
    let sides: Vec<u32> = entries.iter().map(|e| e.picture.width).collect();
    assert_eq!(sides, ico::SIZES);
    for e in &entries {
        assert_eq!(e.png, e.picture.width == 256, "{}", e.picture.width);
        assert_eq!(e.picture.width, e.picture.height);
    }
}

#[test]
fn an_ico_reads_back_as_written() {
    let sizes = ico::ladder(&disc(MASTER, [250, 180, 20]));
    let entries = ico::read(&ico::ico(&sizes)).expect("an icon file");
    for (made, read) in sizes.iter().zip(&entries) {
        assert_eq!(made.to_rgba8(), read.picture.to_rgba8(), "{}", made.width);
    }
}

#[test]
fn what_is_not_an_icon_is_not_read() {
    assert!(ico::read(b"").is_none());
    assert!(ico::read(b"\0\0\x02\0\x01\0").is_none());
    assert!(
        ico::read(&[0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 1, 0, 32, 0, 255, 255, 255, 0, 22, 0, 0, 0])
            .is_none()
    );
}

#[test]
fn every_plate_stays_inside_its_margin_and_fills_its_middle() {
    let side = 128;
    for plate in [
        Plate::Squircle,
        Plate::Rounded,
        Plate::Circle,
        Plate::Hex,
        Plate::Radius(0.0),
        Plate::Radius(0.3),
    ] {
        let edge = (side as f32 * MARGIN).floor() as u32;
        for i in 0..side {
            for (x, y) in [(i, 0), (0, i), (i, side - 1), (side - 1, i)] {
                assert_eq!(
                    plate.coverage(x, y, side as f32),
                    0.0,
                    "{plate:?} at {x},{y}"
                );
            }
            if edge > 1 {
                assert!(plate.coverage(i, edge - 1, side as f32) < 1.0, "{plate:?}");
            }
        }
        assert_eq!(
            plate.coverage(side / 2, side / 2, side as f32),
            1.0,
            "{plate:?}"
        );
    }
    assert_eq!(Plate::None.coverage(64, 64, 128.0), 0.0);
}

#[test]
fn a_glass_plate_is_drawn_as_its_material() {
    let side = 128;
    for glass in Glass::ALL {
        let style = Style {
            plate: Plate::Squircle,
            fill: Fill::Glass(glass),
            ..Style::default()
        };
        let out = render(&Canvas::new(1, 1), &style, side);
        let middle = out.at(side / 2, side / 2 + 10);
        let tint = glass.recipe().tint.dark;
        assert!(
            (middle[3] - tint.a).abs() < 0.08,
            "{glass:?}: alpha {} for a tint of {}",
            middle[3],
            tint.a
        );
        assert_eq!(out.at(0, 0)[3], 0.0, "{glass:?}");
    }
}

#[test]
fn a_glyph_takes_the_colour_asked_for() {
    let glyph = disc(64, [10, 200, 90]);
    let mono = render(
        &glyph,
        &Style {
            colour: GlyphColour::Mono([255, 0, 0]),
            ..Style::default()
        },
        64,
    );
    assert_eq!(srgb(mono.at(32, 32)), [255, 0, 0]);
    let two = render(
        &glyph,
        &Style {
            colour: GlyphColour::Duotone([0, 0, 80], [255, 255, 255]),
            ..Style::default()
        },
        64,
    );
    // A flat glyph as light as this one takes the light colour.
    assert_eq!(srgb(two.at(32, 32)), [255, 255, 255]);
}

#[test]
fn a_glyph_is_as_large_as_asked_and_where_asked() {
    let mut glyph = Canvas::new(40, 40);
    glyph.px.fill([1.0; 4]);
    let side = 200;
    for (scale, offset) in [(1.0, [0.0, 0.0]), (0.5, [0.0, 0.0]), (0.4, [0.2, -0.1])] {
        let out = render(
            &glyph,
            &Style {
                scale,
                offset,
                ..Style::default()
            },
            side,
        );
        let b = out.bounds(0.5).expect("a glyph");
        let want = scale * side as f32 * (1.0 - 2.0 * MARGIN);
        let got = (b[2] - b[0]) as f32;
        assert!((got - want).abs() <= 1.0, "{scale}: {got} for {want}");
        let cx = (b[0] + b[2]) as f32 / 2.0;
        let cy = (b[1] + b[3]) as f32 / 2.0;
        assert!(
            (cx - (side as f32 / 2.0 + offset[0] * side as f32)).abs() <= 1.5,
            "{cx}"
        );
        assert!(
            (cy - (side as f32 / 2.0 + offset[1] * side as f32)).abs() <= 1.5,
            "{cy}"
        );
    }
}

#[test]
fn a_turned_glyph_keeps_its_size() {
    let mut glyph = Canvas::new(40, 40);
    glyph.px.fill([1.0; 4]);
    let area = |c: &Canvas| c.px.iter().map(|p| p[3]).sum::<f32>();
    let flat = render(
        &glyph,
        &Style {
            scale: 0.5,
            ..Style::default()
        },
        160,
    );
    let turned = render(
        &glyph,
        &Style {
            scale: 0.5,
            rotation: 30.0,
            ..Style::default()
        },
        160,
    );
    let (a, b) = (area(&flat), area(&turned));
    assert!((a - b).abs() / a < 0.02, "{a} then {b}");
    assert_ne!(flat, turned);
}

#[test]
fn a_style_out_of_range_is_brought_in() {
    let s = Style {
        plate: Plate::Radius(3.0),
        shadow: 9.0,
        scale: f32::NAN,
        offset: [2.0, f32::INFINITY],
        rotation: -30.0,
        border: Some(Border {
            width: 1.0,
            colour: [0, 0, 0, 255],
        }),
        ..Style::default()
    }
    .clamped();
    assert_eq!(s.plate, Plate::Radius(0.5));
    assert_eq!(s.shadow, 1.0);
    assert_eq!(s.scale, 1.0);
    assert_eq!(s.offset, [0.25, 0.0]);
    assert_eq!(s.rotation, 330.0);
    assert_eq!(s.border.map(|b| b.width), Some(0.06));
}

#[test]
fn an_svg_is_drawn_to_fit() {
    let s = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#ff0000"/></svg>"##;
    let c = svg(s, 40).expect("a picture");
    assert_eq!((c.width, c.height), (40, 40));
    assert_eq!(srgb(c.at(20, 20)), [255, 0, 0]);
    assert_eq!(c.at(20, 2)[3], 0.0);
    assert!(svg("<nope", 40).is_none());
    assert!(svg(s, 0).is_none());
}

#[test]
fn the_master_is_the_source_fitted() {
    let source = disc(48, [255, 255, 255]);
    let m = master(&source);
    assert_eq!((m.width, m.height), (MASTER, MASTER));
    let b = m.bounds(0.5).expect("a disc");
    let want = MASTER as f32 * (1.0 - 2.0 * MARGIN);
    assert!(((b[2] - b[0]) as f32 - want).abs() <= 6.0, "{b:?}");
    assert_eq!(srgb(m.at(MASTER / 2, MASTER / 2)), [255, 255, 255]);
    assert_eq!(m.at(0, 0)[3], 0.0);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 24, ..ProptestConfig::default() })]

    /// On any plate colour, a glyph of any colour ends up readable.
    #[test]
    fn a_glyph_reads_on_any_plate(plate in any::<[u8; 3]>(), glyph in any::<[u8; 3]>()) {
        let mut square = Canvas::new(8, 8);
        square.px.fill([1.0; 4]);
        let style = Style {
            plate: Plate::Rounded,
            fill: Fill::Solid(plate),
            scale: 0.5,
            colour: GlyphColour::Mono(glyph),
            ..Style::default()
        };
        let out = render(&square, &style, 64);
        let g = luminance(straight(out.at(32, 32)));
        let p = luminance(straight(out.at(32, 8)));
        prop_assert!(contrast(g, p) >= MIN_CONTRAST - 0.05, "{} on {:?}", contrast(g, p), plate);
    }

    /// The shift asked for is no more than needed: one step less fails.
    #[test]
    fn a_readable_glyph_is_left_as_it_is(plate in any::<[u8; 3]>(), glyph in any::<[u8; 3]>()) {
        let (g, p) = (linear_rgb(glyph), linear_rgb(plate));
        if contrast(luminance(g), luminance(p)) >= MIN_CONTRAST {
            prop_assert_eq!(needed_shift(g, p, false), 0.0);
            prop_assert_eq!(needed_shift(g, p, true), 0.0);
        }
    }
}

#[test]
fn a_white_glyph_stays_white_on_every_glass() {
    let mut square = Canvas::new(8, 8);
    square.px.fill([1.0; 4]);
    for glass in Glass::ALL {
        let style = Style {
            plate: Plate::Circle,
            fill: Fill::Glass(glass),
            scale: 0.5,
            colour: GlyphColour::Mono([255, 255, 255]),
            ..Style::default()
        };
        let out = render(&square, &style, 96);
        assert_eq!(srgb(out.at(48, 48)), [255, 255, 255], "{glass:?}");
    }
}

#[test]
fn a_glyph_moves_away_from_its_plate() {
    // Green, lighter than purple, is made lighter still.
    let (green, purple) = (
        linear_rgb([0x30, 0xD1, 0x58]),
        linear_rgb([0x8E, 0x5B, 0xEC]),
    );
    assert!(needed_shift(green, purple, false) > 0.0);
    // Grey, darker than white, darker still.
    let (grey, white) = (linear_rgb([0xD0, 0xD0, 0xD0]), linear_rgb([255, 255, 255]));
    assert!(needed_shift(grey, white, false) < 0.0);
    // Black on a dark grey cannot get darker enough: it is made lighter.
    let (black, dark) = (linear_rgb([0, 0, 0]), linear_rgb([0x50, 0x50, 0x50]));
    assert!(needed_shift(black, dark, false) > 0.0);
    // Red on its own red goes the shorter way: lighter.
    let red = linear_rgb([0xE5, 0x48, 0x4D]);
    assert!(needed_shift(red, red, false) > 0.0);
    // On glass, lighter even where darker would read.
    let (dim, glass) = (
        linear_rgb([0x30, 0x30, 0x30]),
        linear_rgb([0x70, 0x70, 0x70]),
    );
    assert!(needed_shift(dim, glass, false) < 0.0);
    assert!(needed_shift(dim, glass, true) > 0.0);
}

#[test]
fn a_dark_glyph_is_lifted_on_dark_glass() {
    let mut square = Canvas::new(8, 8);
    square.px.fill([1.0; 4]);
    for glass in [Glass::Smoked, Glass::Liquid, Glass::Frosted] {
        let style = Style {
            plate: Plate::Squircle,
            fill: Fill::Glass(glass),
            scale: 0.5,
            colour: GlyphColour::Mono([0x1A, 0x1A, 0x1A]),
            ..Style::default()
        };
        let out = render(&square, &style, 96);
        // Never the darker way: on a dark desktop that would vanish.
        let y = luminance(straight(out.at(48, 48)));
        assert!(y > 0.1, "{glass:?}: {y}");
    }
}

#[test]
fn on_a_light_desktop_a_glyph_on_glass_is_made_dark() {
    let mut square = Canvas::new(8, 8);
    square.px.fill([1.0; 4]);
    for glass in [Glass::Clear, Glass::Liquid] {
        let style = Style {
            plate: Plate::Squircle,
            fill: Fill::Glass(glass),
            scale: 0.5,
            colour: GlyphColour::Mono([255, 255, 255]),
            ..Style::default()
        };
        let out = super::style::render_over(&square, &style, 96, [0xEC, 0xEC, 0xF0]);
        let y = luminance(straight(out.at(48, 48)));
        assert!(y < 0.3, "{glass:?}: {y}");
    }
}

#[test]
fn a_picture_with_round_corners_is_clear_past_them() {
    let mut c = Canvas::from_rgba8(40, 20, &[0x20, 0x20, 0x20, 0xFF].repeat(40 * 20)).unwrap();
    let whole = c.clone();
    c.round_corners(6.0);
    // Each corner pixel clear; the middle of each side and the middle as
    // they were.
    for (x, y) in [(0, 0), (39, 0), (0, 19), (39, 19)] {
        assert_eq!(c.at(x, y)[3], 0.0, "({x}, {y})");
    }
    for (x, y) in [(20, 0), (0, 10), (39, 10), (20, 19), (20, 10), (6, 6)] {
        assert_eq!(c.at(x, y), whole.at(x, y), "({x}, {y})");
    }
    // On the arc, partly: the pixel where the arc crosses the diagonal.
    let edge = c.at(1, 1)[3];
    assert!(edge > 0.0 && edge < 1.0, "{edge}");
    // Colours stay premultiplied: no channel above its alpha.
    let p = c.at(1, 1);
    assert!(p[0] <= p[3] + 1e-6);
}

#[test]
fn a_picture_goes_to_the_screen_and_back_as_it_was() {
    let rgba: Vec<u8> = (0..16u32 * 16)
        .flat_map(|i| {
            [
                (i * 7) as u8,
                (i * 3) as u8,
                200,
                if i % 5 == 0 { 0x80 } else { 0xFF },
            ]
        })
        .collect();
    let c = Canvas::from_rgba8(16, 16, &rgba).unwrap();
    let bgra = c.to_bgra8_premultiplied();
    assert_eq!(bgra.len(), 16 * 16 * 4);
    // An opaque pixel: its bytes, in the other order.
    assert_eq!(&bgra[4..8], &[200, 3, 7, 0xFF]);
    // Back: the same, but what multiplying by a half alpha rounded away.
    let back = Canvas::from_bgra8_premultiplied(16, 16, &bgra).unwrap();
    for (i, (a, b)) in back.to_rgba8().into_iter().zip(c.to_rgba8()).enumerate() {
        let most = if i % 4 == 3 { 0 } else { 2 };
        assert!(a.abs_diff(b) <= most, "byte {i}: {a} for {b}");
    }
}
