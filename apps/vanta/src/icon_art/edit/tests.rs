use super::*;

/// A `side`-pixel picture of `back` with a disc of `front` in its middle,
/// radius `r` pixels, its edge mixed over one pixel.
fn disc(side: u32, back: [u8; 3], front: [u8; 3], r: f32) -> Canvas {
    let mut rgba = Vec::new();
    let c = side as f32 / 2.0;
    for y in 0..side {
        for x in 0..side {
            let d = (x as f32 + 0.5 - c).hypot(y as f32 + 0.5 - c);
            let t = (r - d + 0.5).clamp(0.0, 1.0);
            for k in 0..3 {
                rgba.push((f32::from(back[k]) * (1.0 - t) + f32::from(front[k]) * t).round() as u8);
            }
            rgba.push(255);
        }
    }
    Canvas::from_rgba8(side, side, &rgba).unwrap()
}

#[test]
fn a_plain_background_goes_and_the_subject_stays() {
    let p = disc(64, [250, 250, 250], [200, 30, 30], 20.0);
    let cut = without_background(&p, 0.2);
    // The corners and the space round the disc are clear.
    for (x, y) in [(0, 0), (63, 0), (0, 63), (63, 63), (4, 32), (32, 6)] {
        assert_eq!(cut.at(x, y)[3], 0.0, "({x}, {y})");
    }
    // The disc is whole.
    for (x, y) in [(32, 32), (20, 32), (32, 44)] {
        assert_eq!(cut.at(x, y), p.at(x, y), "({x}, {y})");
    }
    // Its edge is soft: some pixels part kept, none of them the
    // background's colour at full strength.
    let edge: Vec<f32> = cut
        .px
        .iter()
        .map(|q| q[3])
        .filter(|a| *a > 0.0 && *a < 1.0)
        .collect();
    assert!(!edge.is_empty(), "a soft edge");
}

#[test]
fn a_background_not_joined_to_a_corner_is_kept() {
    // A white ring inside the red disc is not reached from the corners.
    let mut p = disc(64, [250, 250, 250], [200, 30, 30], 24.0);
    let hole = disc(64, [0, 0, 0], [250, 250, 250], 6.0);
    for (i, q) in hole.px.iter().enumerate() {
        if q[0] > 0.5 {
            p.px[i] = *q;
        }
    }
    let cut = without_background(&p, 0.2);
    assert_eq!(cut.at(32, 32), p.at(32, 32), "the hole inside stays");
    assert_eq!(cut.at(1, 1)[3], 0.0);
}

#[test]
fn no_tolerance_takes_only_the_corners_own_colour_and_a_clear_corner_nothing() {
    let p = disc(32, [250, 250, 250], [200, 30, 30], 10.0);
    let cut = without_background(&p, 0.0);
    assert_eq!(cut.at(0, 0)[3], 0.0, "the very colour goes");
    assert_eq!(cut.at(16, 16), p.at(16, 16));
    let clear = Canvas::new(16, 16);
    assert_eq!(without_background(&clear, 0.5), clear);
}

#[test]
fn a_dab_clears_its_disc_and_leaves_the_rest() {
    let p = disc(100, [10, 120, 220], [10, 120, 220], 0.0);
    let cut = erased(
        &p,
        &[Dab {
            x: 0.25,
            y: 0.5,
            r: 0.105,
        }],
    );
    assert_eq!(cut.at(25, 50)[3], 0.0, "its middle");
    assert_eq!(cut.at(25, 42)[3], 0.0, "inside it");
    assert_eq!(cut.at(25, 62), p.at(25, 62), "past it");
    assert_eq!(cut.at(75, 50), p.at(75, 50), "elsewhere");
    // Its edge is soft.
    let a = cut.at(35, 50)[3];
    assert!(a > 0.0 && a < 1.0, "{a}");
    // It stays where it is at any size.
    let big = erased(
        &p.resized(200, 200),
        &[Dab {
            x: 0.25,
            y: 0.5,
            r: 0.1,
        }],
    );
    assert_eq!(big.at(50, 100)[3], 0.0);
}

/// A clear `side`-pixel square with an opaque disc of radius `r` in its
/// middle.
fn dot(side: u32, r: f32) -> Canvas {
    let mut c = Canvas::new(side, side);
    let m = side as f32 / 2.0;
    for (i, p) in c.px.iter_mut().enumerate() {
        let x = (i as u32 % side) as f32 + 0.5 - m;
        let y = (i as u32 / side) as f32 + 0.5 - m;
        let t = (r - x.hypot(y) + 0.5).clamp(0.0, 1.0);
        *p = [0.2 * t, 0.3 * t, 0.8 * t, t];
    }
    c
}

#[test]
fn an_icon_is_made_as_large_as_its_neighbours_look() {
    // Neighbours a 48-pixel square in 64: they look 0.75 of their side.
    let mut wide = Canvas::new(64, 64);
    let mut square = Canvas::new(48, 48);
    square.px.iter_mut().for_each(|p| *p = [0.5, 0.5, 0.5, 1.0]);
    wide.place(&square, 8, 8);
    let target = median_size(&[wide.clone(), Canvas::new(64, 64), wide]).unwrap();
    assert!((target - 0.75).abs() < 1e-3, "{target}");
    // A small disc grows to look as large.
    let icon = dot(64, 12.0);
    let sized = sized_to(&icon, target);
    assert!(
        (visual_size(&sized) - target).abs() < 0.02,
        "{}",
        visual_size(&sized)
    );
    // As large as its square holds, no larger.
    let b = sized_to(&icon, 2.0).bounds(0.5).unwrap();
    assert!(b[0] <= 1 && b[2] >= 63, "{b:?}");
    // Already the size: the same.
    assert_eq!(sized_to(&icon, visual_size(&icon)), icon);
    assert_eq!(median_size(&[Canvas::new(8, 8)]), None);
}

#[test]
fn the_preview_shows_the_icon_on_each_desktop_and_on_the_taskbar() {
    let mut big = Canvas::new(20, 20);
    big.px.iter_mut().for_each(|p| *p = [1.0, 0.0, 0.0, 1.0]);
    let mut small = Canvas::new(8, 8);
    small.px.iter_mut().for_each(|p| *p = [0.0, 1.0, 0.0, 1.0]);
    let mut other = Canvas::new(8, 8);
    other.px.iter_mut().for_each(|p| *p = [0.0, 0.0, 1.0, 1.0]);
    let mut wall = Canvas::new(40, 40);
    wall.px.iter_mut().for_each(|p| *p = [0.5, 0.5, 0.0, 1.0]);
    let at = Stage {
        width: 120,
        height: 60,
        bar: 16,
        button: 12,
        radius: 4.0,
        rtl: false,
        light_bar: false,
    };
    let out = preview(&big, &small, [&other, &other], Some(&wall), [1, 2, 3], at);
    assert_eq!((out.width, out.height), (120, 60));
    let red = [1.0, 0.0, 0.0, 1.0];
    // Each desktop: its ground at a corner, the icon in its middle.
    let dark = linear_rgb(DARK_DESK);
    let light = linear_rgb(LIGHT_DESK);
    assert_eq!(out.at(6, 6), [dark[0], dark[1], dark[2], 1.0]);
    assert_eq!(out.at(46, 6), [light[0], light[1], light[2], 1.0]);
    assert_eq!(out.at(86, 6), [0.5, 0.5, 0.0, 1.0]);
    for x in [20, 60, 100] {
        assert_eq!(out.at(x, 22), red, "{x}");
    }
    // The taskbar: the icon between the two others, on its ground.
    let bar = linear_rgb(DARK_BAR);
    assert_eq!(out.at(2, 50), [bar[0], bar[1], bar[2], 1.0]);
    assert_eq!(out.at(60, 52), [0.0, 1.0, 0.0, 1.0]);
    assert_eq!(out.at(48, 52), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(out.at(72, 52), [0.0, 0.0, 1.0, 1.0]);
    // Round corners.
    assert_eq!(out.at(0, 0)[3], 0.0);
    // Right to left: the dark desktop on the right.
    let rtl = preview(
        &big,
        &small,
        [&other, &other],
        None,
        [1, 2, 3],
        Stage { rtl: true, ..at },
    );
    assert_eq!(rtl.at(110, 6), [dark[0], dark[1], dark[2], 1.0]);
    let wall = linear_rgb([1, 2, 3]);
    assert_eq!(rtl.at(10, 6), [wall[0], wall[1], wall[2], 1.0]);
}

#[test]
fn the_checkerboard_alternates_its_squares() {
    let c = checkerboard(8, 4);
    let at = |x: u32, y: u32| c.px[(y * 8 + x) as usize];
    assert_eq!(at(0, 0), at(7, 7));
    assert_eq!(at(4, 0), at(0, 4));
    assert_ne!(at(0, 0), at(4, 0));
    assert!(c.px.iter().all(|p| p[3] == 1.0));
}
