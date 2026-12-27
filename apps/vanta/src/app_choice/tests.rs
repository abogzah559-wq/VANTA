use super::*;
use crate::icon_art::{Fill, Plate};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vanta-choice-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// A `side`-pixel picture: a blue square on white.
fn picture(side: u32) -> Canvas {
    let mut rgba = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let inside =
                (side / 4..side * 3 / 4).contains(&x) && (side / 4..side * 3 / 4).contains(&y);
            rgba.extend_from_slice(if inside {
                &[30, 80, 220, 255]
            } else {
                &[255, 255, 255, 255]
            });
        }
    }
    Canvas::from_rgba8(side, side, &rgba).unwrap()
}

#[test]
fn choices_are_kept_and_read_back() {
    let data = folder("kept");
    assert_eq!(Choices::load(&data), Choices::default(), "none at first");
    let mut c = Choices::default();
    c.0.insert("notepad".into(), Choice::Own);
    c.0.insert(
        "steam:70".into(),
        Choice::Styled(Styled {
            source: Source::Picture("ab.png".into()),
            style: Style {
                plate: Plate::Circle,
                fill: Fill::Solid([1, 2, 3]),
                ..Style::default()
            },
            size: Some(0.7),
            cut: Cut {
                background: Some(0.2),
                dabs: vec![Dab {
                    x: 0.1,
                    y: 0.2,
                    r: 0.05,
                }],
            },
        }),
    );
    c.save(&data).unwrap();
    assert_eq!(Choices::load(&data), c);
    assert_eq!(c.get("notepad"), Some(&Choice::Own));
    // A file it cannot read is no choice.
    std::fs::write(data.join(FILE), b"{").unwrap();
    assert_eq!(Choices::load(&data), Choices::default());
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn a_picture_is_kept_once_by_its_bytes_and_read_back() {
    let data = folder("pictures");
    let p = picture(16);
    let name = keep_picture(&data, &p).unwrap();
    assert_eq!(keep_picture(&data, &p).unwrap(), name, "the same name");
    assert_eq!(std::fs::read_dir(data.join(PICTURES)).unwrap().count(), 1);
    assert!(name.ends_with(".png") && name.len() == 20, "{name}");
    let back = read_picture(&data, &name).unwrap();
    assert_eq!(back.to_rgba8(), p.to_rgba8());
    assert_ne!(keep_picture(&data, &picture(20)).unwrap(), name);
    assert!(read_picture(&data, "none.png").is_none());
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn a_style_on_a_picture_draws_it_without_its_background() {
    let styled = Styled {
        source: Source::Picture("p.png".into()),
        cut: Cut {
            background: Some(0.2),
            dabs: Vec::new(),
        },
        ..Styled::default()
    };
    let p = picture(32);
    let g = glyph(&styled, None, Some(&p)).unwrap();
    assert_eq!(g.at(0, 0)[3], 0.0, "the white is gone");
    assert_eq!(g.at(16, 16), p.at(16, 16));
    assert!(glyph(&styled, Some(&p), None).is_none(), "no picture");
    // No plate, its own colours: the square alone, filling the icon
    // inside the pipeline's margin.
    let drawn = draw(&g, &styled, 64);
    assert_eq!(drawn.bounds(0.5), Some([2, 2, 62, 62]));
    // Made the size of the apps beside it.
    let smaller = Styled {
        size: Some(0.5),
        ..styled.clone()
    };
    let d = draw(&g, &smaller, 64);
    assert!((edit::visual_size(&d) - 0.5).abs() < 0.02);
    // The icon file has every size.
    let entries = icon_art::ico::read(&ico(&g, &styled)).unwrap();
    assert_eq!(entries.len(), 10);
}

#[test]
fn a_style_on_its_own_icon_draws_its_symbol_on_the_new_plate() {
    let own = picture(32);
    let styled = Styled {
        style: Style {
            plate: Plate::Circle,
            fill: Fill::Solid([200, 30, 30]),
            scale: 0.5,
            ..Style::default()
        },
        ..Styled::default()
    };
    let g = glyph(&styled, Some(&own), None).unwrap();
    let drawn = draw(&g, &styled, 64);
    // The plate is red where the old tile (white) was.
    let p = drawn.at(32, 8);
    assert!(p[0] > p[1] * 4.0 && p[3] > 0.99, "{p:?}");
    // A circle: its corner is clear.
    assert_eq!(drawn.at(1, 1)[3], 0.0);
}

#[test]
fn each_style_has_its_own_name() {
    let a = Styled::default();
    let b = Styled {
        size: Some(0.6),
        ..Styled::default()
    };
    assert_eq!(a.key(), Styled::default().key());
    assert_ne!(a.key(), b.key());
}
