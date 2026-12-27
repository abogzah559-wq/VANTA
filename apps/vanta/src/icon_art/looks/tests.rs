use super::*;
use crate::icon_art::colour::{contrast, luminance};
use crate::icon_art::style::{DARK_DESKTOP, LIGHT_DESKTOP, MIN_CONTRAST};

const SIDE: u32 = 128;

/// The looks VANTA draws (Auto draws Dark or Light).
const DRAWN: [Look; 5] = [
    Look::Dark,
    Look::Light,
    Look::Clear,
    Look::Smoked,
    Look::Tinted,
];

fn look(l: Look) -> AppLook {
    AppLook {
        look: l,
        tint: Tint::default(),
    }
}

/// Free-standing symbols, as desktop programs' icons are: a navy and a
/// black outline, a white one and a disc of three colours.
fn free_standing() -> Vec<(&'static str, Canvas)> {
    let outline = |colour: &str| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 24 24"><path d="M5 5 L19 12 L5 19 Z" fill="none" stroke="{colour}" stroke-width="2.5" stroke-linejoin="round"/></svg>"#
        )
    };
    let disc = r##"<svg xmlns="http://www.w3.org/2000/svg" width="256" height="256" viewBox="0 0 256 256"><path d="M128 128 L128 16 A112 112 0 0 1 225 184 Z" fill="#DB4437"/><path d="M128 128 L225 184 A112 112 0 0 1 31 184 Z" fill="#F4B400"/><path d="M128 128 L31 184 A112 112 0 0 1 128 16 Z" fill="#0F9D58"/><circle cx="128" cy="128" r="44" fill="#ffffff"/><circle cx="128" cy="128" r="34" fill="#4285F4"/></svg>"##;
    vec![
        ("navy", super::super::svg(&outline("#1B2A4A"), 256).unwrap()),
        (
            "black",
            super::super::svg(&outline("#000000"), 256).unwrap(),
        ),
        (
            "white",
            super::super::svg(&outline("#FFFFFF"), 256).unwrap(),
        ),
        ("disc", super::super::svg(disc, 256).unwrap()),
    ]
}

fn samples() -> Vec<(String, Canvas)> {
    (0..SAMPLES.len())
        .map(|i| (format!("{:?}", SAMPLES[i].0), sample(i, 256).unwrap()))
        .collect()
}

/// How well `icon`'s symbol reads in `look` while Windows is `dark` or not:
/// its mean lightness where it is drawn whole against the plate's there, both
/// over a desktop of the colour `desk` (glass lets it through).
fn reads(icon: &Canvas, look: AppLook, dark: bool, desk: [u8; 3]) -> f32 {
    let parts = split(icon);
    let st = style(look.look, look.tint, &parts).unwrap();
    let full = draw(icon, look, dark, SIDE).unwrap();
    let plate = render(&Canvas::new(1, 1), &st, SIDE);
    let alone = render(
        &parts.symbol,
        &Style {
            plate: Plate::None,
            fill: Fill::None,
            ..st
        },
        SIDE,
    );
    let d = crate::icon_art::canvas::linear_rgb(desk);
    let desk = [d[0], d[1], d[2], 1.0];
    let seen = |p| straight(crate::icon_art::canvas::over(p, desk));
    let (mut g, mut p, mut n) = (0.0, 0.0, 0.0);
    for i in 0..full.px.len() {
        if alone.px[i][3] >= 0.95 {
            g += luminance(seen(full.px[i]));
            p += luminance(seen(plate.px[i]));
            n += 1.0;
        }
    }
    assert!(n > 0.0, "the symbol is drawn");
    contrast(g / n, p / n)
}

#[test]
fn every_look_keeps_every_symbol_readable() {
    let mut icons = samples();
    icons.extend(free_standing().into_iter().map(|(n, c)| (n.to_owned(), c)));
    let mut tints = vec![Tint::default()];
    for hue in [0.0, 60.0, 120.0, 300.0] {
        for brightness in [0.1, 0.5, 0.95] {
            tints.push(Tint {
                hue,
                strength: 1.0,
                brightness,
            });
        }
    }
    for (name, icon) in &icons {
        for l in DRAWN {
            let list = if l == Look::Tinted {
                tints.clone()
            } else {
                vec![Tint::default()]
            };
            for tint in list {
                // A symbol of several shades is made darker as one, by the
                // middle of them.
                for (dark, desk, less) in [(true, DARK_DESKTOP, 0.05), (false, LIGHT_DESKTOP, 0.15)]
                {
                    let c = reads(icon, AppLook { look: l, tint }, dark, desk);
                    assert!(
                        c >= MIN_CONTRAST - less,
                        "{name} in {l:?} ({tint:?}) reads at {c:.2}, dark: {dark}"
                    );
                }
            }
        }
    }
}

/// Windows' taskbar is light and the wallpaper dark: one icon is on both.
#[test]
fn a_symbol_on_glass_for_a_light_windows_is_seen_on_a_dark_wallpaper_too() {
    for (name, icon) in samples() {
        for l in [Look::Clear, Look::Smoked] {
            let c = reads(&icon, look(l), false, DARK_DESKTOP);
            println!("{name} {l:?} {c:.2}");
            assert!(c >= 1.8, "{name} in {l:?} reads at {c:.2}");
        }
    }
}

#[test]
fn a_tiles_symbol_is_set_without_its_tile() {
    for (i, (name, icon)) in samples().iter().enumerate() {
        let parts = split(icon);
        let tile = parts.tile.unwrap_or_else(|| panic!("{name} is a tile"));
        assert!(dist(tile, SAMPLES[i].1) < 6.0, "{name}: {tile:?}");
        // Nothing of the tile is left: what remains is the white symbol.
        let b = parts.symbol.bounds(1.0 / 255.0).unwrap();
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        assert!(w.max(h) < 256 * 7 / 10, "{name}: {w} × {h}");
        for p in parts.symbol.px.iter().filter(|p| p[3] > 0.1) {
            let c = srgb(straight(*p));
            assert!(dist(c, tile) > 25.0, "{name}: {c:?} is the tile's");
        }
    }
}

#[test]
fn a_shape_of_one_colour_stays_whole() {
    let square = Canvas::from_rgba8(64, 64, &[200, 40, 40, 255].repeat(64 * 64)).unwrap();
    let parts = split(&square);
    assert_eq!(parts.tile, None);
    assert_eq!(parts.symbol.px, square.px);
    for (name, icon) in free_standing() {
        assert_eq!(split(&icon).tile, None, "{name} has no tile");
    }
}

#[test]
fn no_edge_keeps_the_tiles_colour() {
    // On glass the symbol is grey: any colour left is the tile's (the
    // "leak" of 0.1.0).
    for (name, icon) in samples() {
        for l in [Look::Clear, Look::Smoked] {
            let out = draw(&icon, look(l), true, SIDE).unwrap();
            let plate = render(
                &Canvas::new(1, 1),
                &style(l, Tint::default(), &split(&icon)).unwrap(),
                SIDE,
            );
            for (i, p) in out.px.iter().enumerate() {
                let (c, under) = (srgb(straight(*p)), srgb(straight(plate.px[i])));
                let chroma = |c: [u8; 3]| c.iter().max().unwrap() - c.iter().min().unwrap();
                assert!(
                    chroma(c) <= chroma(under) + 4,
                    "{name} in {l:?}: {c:?} over {under:?}"
                );
            }
        }
    }
}

#[test]
fn dark_and_light_keep_the_apps_colour() {
    let (name, icon) = &samples()[0];
    let blue = |l: Look| {
        let out = draw(icon, look(l), true, SIDE).unwrap();
        let parts = split(&out);
        let c = symbol_colour(&parts.symbol).unwrap();
        assert!(c[2] > c[0] && c[2] > c[1], "{name} in {l:?} is blue: {c:?}");
    };
    blue(Look::Dark);
    blue(Look::Light);
}

#[test]
fn auto_draws_as_windows_is() {
    let (_, icon) = &samples()[2];
    let auto = look(Look::Auto);
    assert_eq!(
        draw(icon, auto, true, SIDE).unwrap().px,
        draw(icon, look(Look::Dark), true, SIDE).unwrap().px
    );
    assert_eq!(
        draw(icon, auto, false, SIDE).unwrap().px,
        draw(icon, look(Look::Light), false, SIDE).unwrap().px
    );
}

#[test]
fn the_apps_own_icon_is_left_alone() {
    let (_, icon) = &samples()[1];
    assert!(draw(icon, look(Look::Original), true, SIDE).is_none());
    assert!(ico(icon, look(Look::Original), false).is_none());
}

#[test]
fn tinted_follows_its_sliders() {
    let (_, icon) = &samples()[5];
    let symbol = |tint: Tint| {
        let st = style(Look::Tinted, tint, &split(icon)).unwrap();
        match st.colour {
            GlyphColour::Duotone(_, light) | GlyphColour::Mono(light) => light,
            other => panic!("{other:?}"),
        }
    };
    let base = Tint::default();
    let red = symbol(Tint { hue: 0.0, ..base });
    let green = symbol(Tint { hue: 120.0, ..base });
    assert!(red[0] > red[1] && green[1] > green[0], "{red:?} {green:?}");
    let dim = symbol(Tint {
        brightness: 0.3,
        ..base
    });
    let bright = symbol(Tint {
        brightness: 0.9,
        ..base
    });
    assert!(
        luminance(dim.map(crate::icon_art::canvas::linear))
            < luminance(bright.map(crate::icon_art::canvas::linear))
    );
    let grey = symbol(Tint {
        strength: 0.0,
        ..base
    });
    assert!(neutral(grey), "{grey:?}");
}

#[test]
fn a_look_makes_an_icon_file_of_every_size() {
    let (_, icon) = &samples()[3];
    let bytes = ico(icon, look(Look::Dark), true).unwrap();
    let sizes: Vec<u32> = crate::icon_art::ico::read(&bytes)
        .unwrap()
        .iter()
        .map(|e| e.picture.width)
        .collect();
    assert_eq!(sizes, crate::icon_art::ico::SIZES);
}

#[test]
fn a_cards_samples_sit_on_the_desktop_four_to_a_row() {
    let own: Vec<Canvas> = samples().into_iter().map(|(_, c)| c).collect();
    let at = Sheet {
        side: 32,
        gap: 8,
        pad: 12,
        radius: 6.0,
        rtl: false,
    };
    let card = sheet(&own, look(Look::Clear), true, at);
    assert_eq!(
        (card.width, card.height),
        (12 * 2 + 4 * 32 + 3 * 8, 12 * 2 + 2 * 32 + 8)
    );
    // The desktop around and between them, whole.
    let desk = crate::icon_art::canvas::linear_rgb(crate::icon_art::style::DARK_DESKTOP);
    for (x, y) in [
        (6, 0),
        (5, 50),
        (12 + 32 + 4, 30),
        (card.width - 1, card.height - 7),
    ] {
        let p = card.at(x, y);
        assert!((p[3] - 1.0).abs() < 1e-4, "({x}, {y}) is see-through");
        assert!(
            (0..3).all(|k| (p[k] - desk[k]).abs() < 1e-4),
            "({x}, {y}) is not the desktop"
        );
    }
    // Each sample where its place is: the second row's last is Settings.
    let drawn = draw(&own[7], look(Look::Clear), true, 32).unwrap();
    let [r, g, b] = crate::icon_art::style::DARK_DESKTOP;
    let mut alone = Canvas::from_rgba8(32, 32, &[r, g, b, 0xFF].repeat(32 * 32)).unwrap();
    alone.place(&drawn, 0, 0);
    let (x0, y0) = (12 + 3 * (32 + 8), 12 + 32 + 8);
    for (x, y) in [(16, 16), (4, 16), (16, 28)] {
        assert_eq!(card.at(x0 + x, y0 + y), alone.at(x, y));
    }
    // Its corners round.
    assert_eq!(card.at(0, 0)[3], 0.0);
    // From the right in Arabic: Settings first in its row.
    let rtl = sheet(&own, look(Look::Clear), true, Sheet { rtl: true, ..at });
    for (x, y) in [(16, 16), (4, 16), (16, 28)] {
        assert_eq!(rtl.at(12 + x, y0 + y), alone.at(x, y));
    }
    // The app's own icons are shown as they are.
    let original = sheet(&own, look(Look::Original), true, at);
    assert!(original.at(12 + 16, 12 + 16)[3] > 0.99);
}
