//! `04` S1.4's measure on the screen: icons drawn at 48 and 64 DIP, at
//! 100, 125 and 150 %, by the picture the bar draws them with, are as sharp
//! as each app's 256-pixel source made smaller (SSIM >= 0.97), and are
//! the loaded pixels drawn pixel for pixel. The icons are read as the bar
//! reads icons larger than Windows' taskbar draws them
//! (`vanta_shell::icons::load_icon_scaled`). The window opens off every
//! screen.
#![cfg(windows)]

#[path = "../../../crates/vanta-ui/tests/common/mod.rs"]
mod common;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use vanta_shell::icons::{self, IconImage};
use vanta_shell::imagery;
use vanta_ui::access::Words;
use vanta_ui::layout::{Align, Axis, Direction, Insets, Justify, Kind, NodeId, Props, Stack};
use vanta_ui::tokens::Theme;
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::Widget;
use vanta_ui::{Ui, Window, WindowOptions};

/// The sizes measured, DIPs.
const SIZES: [f32; 2] = [48.0, 64.0];

/// Programs Windows ships, File Explorer and Store apps as the bar names
/// them; those this Windows does not have are left out.
fn apps() -> Vec<String> {
    let windir = std::env::var("WINDIR").unwrap();
    let mut apps: Vec<String> = [
        "explorer.exe",
        r"System32\notepad.exe",
        r"System32\charmap.exe",
        r"System32\msinfo32.exe",
        r"System32\cmd.exe",
        r"System32\taskmgr.exe",
        r"System32\dxdiag.exe",
    ]
    .iter()
    .map(|p| format!(r"{windir}\{p}"))
    .filter(|p| std::path::Path::new(p).exists())
    .collect();
    apps.extend(
        [
            "Microsoft.WindowsStore_8wekyb3d8bbwe!App",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            "Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App",
        ]
        .iter()
        .map(|aumid| format!(r"shell:AppsFolder\{aumid}"))
        .filter(|id| vanta_shell::pins::app_exists(id)),
    );
    apps
}

/// A window at `scale` showing a picture of each size in a row.
fn stage(ui: &Rc<Ui>, scale: f32) -> (Window, View, Vec<Picture>) {
    let window = Window::new(
        ui,
        &WindowOptions {
            title: "vanta icons test",
            size: (200.0, 100.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: Some(scale),
            ..WindowOptions::default()
        },
    )
    .unwrap();
    let made: Rc<RefCell<Vec<Picture>>> = Rc::default();
    let build: Build = {
        let made = Rc::clone(&made);
        Rc::new(move |b| {
            let row = b.tree().add(
                Kind::Stack(Stack {
                    axis: Axis::Horizontal,
                    gap: 16.0,
                    justify: Justify::Start,
                    align: Align::Start,
                    wrap: false,
                    line_gap: 0.0,
                }),
                Props::aligned(Align::Start, Align::Start),
            );
            let page = b.page();
            b.tree().append(page, row);
            let mut pictures = Vec::new();
            for size in SIZES {
                let cx = Rc::clone(b.cx());
                let picture = Picture::new(&cx, b.tree(), size);
                b.tree().append(row, picture.node());
                b.still(picture.clone());
                pictures.push(picture);
            }
            *made.borrow_mut() = pictures;
            Ok(())
        })
    };
    let view = View::new(
        ui,
        &window,
        Theme::Dark,
        Direction::Ltr,
        Words::default(),
        build,
    )
    .unwrap();
    let pictures = made.borrow().clone();
    (window, view, pictures)
}

#[test]
fn icons_drawn_at_48_and_64_dip_are_pixel_sharp() {
    let _only = common::exclusive();
    // Its thread is a single-threaded apartment: the shell reads there.
    let ui = Ui::new().unwrap();
    let apps = apps();
    let mut report = String::new();
    let mut worst = (1.0f64, String::new());
    let mut measured = 0;
    for scale in [1.0f32, 1.25, 1.5] {
        let (window, view, pictures) = stage(&ui, scale);
        assert_eq!(window.scale(), scale);
        for app in &apps {
            let source = icons::load_icon(app, 256, false).unwrap();
            let mut wanted = Vec::new();
            for (size, picture) in SIZES.iter().zip(&pictures) {
                let px = (size * scale).round() as u32;
                let icon = icons::load_icon_scaled(app, px, false)
                    .unwrap_or_else(|e| panic!("{app} at {px} px: {e}"));
                picture
                    .set_pixels(Some(Rc::new(Pixels {
                        width: icon.width,
                        height: icon.height,
                        bgra: icon.bgra.clone(),
                    })))
                    .unwrap();
                wanted.push((picture.node(), px, icon));
            }
            ui.run_until(|| false, Duration::from_millis(120)).unwrap();
            let shot = common::capture(window.hwnd().unwrap(), true).unwrap();
            // The window's own colour, right of the pictures.
            let ground = shot.rgb(shot.width - 2, shot.height - 2);
            for (node, px, icon) in wanted {
                let at = format!("{app} at {px} px (x{scale})");
                let (x, y) = origin(&view, node, scale);
                let drawn = region(&shot, x, y, px as i32);
                let reference = imagery::smaller(&source, px).unwrap();
                let sharp = ssim(&drawn, &over(&reference, ground), px as usize);
                let same = ssim(&drawn, &over(&icon, ground), px as usize);
                report.push_str(&format!(
                    "{at}: SSIM {sharp:.4} against the 256-px source, {same:.4} against the pixels given\n"
                ));
                // Drawn pixel for pixel: what was given is what shows.
                assert!(same >= 0.995, "{at}: drawn {same:.4} of the pixels given");
                measured += 1;
                if sharp < worst.0 {
                    worst = (sharp, at);
                }
            }
        }
        window.close();
    }
    eprint!("{report}");
    if let Some(out) = std::env::var_os("VANTA_ICON_REPORT") {
        std::fs::write(out, &report).unwrap();
    }
    assert!(measured >= 30, "{measured} measured:\n{report}");
    assert!(
        worst.0 >= 0.97,
        "worst {:.4}: {}\n{report}",
        worst.0,
        worst.1
    );
}

/// Where `node` is drawn, in the window's pixels: on whole pixels.
fn origin(view: &View, node: NodeId, scale: f32) -> (i32, i32) {
    let frame = view.with_tree(|t| t.frame(node)).unwrap();
    let (x, y) = (frame.x * scale, frame.y * scale);
    assert!(
        (x - x.round()).abs() < 0.01 && (y - y.round()).abs() < 0.01,
        "drawn off whole pixels: ({x}, {y})"
    );
    (x.round() as i32, y.round() as i32)
}

/// The luminance of the `side`-pixel square at (x, y) of the shot.
fn region(shot: &common::Image, x: i32, y: i32, side: i32) -> Vec<f64> {
    let mut out = Vec::with_capacity((side * side) as usize);
    for j in 0..side {
        for i in 0..side {
            let [r, g, b] = shot.rgb(x + i, y + j);
            out.push(luma([r, g, b].map(f64::from)));
        }
    }
    out
}

/// The luminance of `icon` (premultiplied BGRA) over `ground`.
fn over(icon: &IconImage, ground: [u8; 3]) -> Vec<f64> {
    icon.bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let cover = 1.0 - f64::from(p[3]) / 255.0;
            let rgb = [2, 1, 0].map(|i| f64::from(p[i]));
            let under = ground.map(f64::from);
            luma([0, 1, 2].map(|c| rgb[c] + under[c] * cover))
        })
        .collect()
}

fn luma([r, g, b]: [f64; 3]) -> f64 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// Mean SSIM (Wang et al. 2004) of two `side`-square luminance images:
/// an 11-tap Gaussian window (sigma 1.5), C1 = (0.01 L)^2, C2 = (0.03 L)^2.
fn ssim(a: &[f64], b: &[f64], side: usize) -> f64 {
    const RADIUS: usize = 5;
    let weights: Vec<f64> = (0..=2 * RADIUS)
        .map(|i| {
            let d = i as f64 - RADIUS as f64;
            (-(d * d) / (2.0 * 1.5 * 1.5)).exp()
        })
        .collect();
    let (c1, c2) = ((0.01f64 * 255.0).powi(2), (0.03f64 * 255.0).powi(2));
    let mut total = 0.0;
    let mut count = 0usize;
    for y in RADIUS..side - RADIUS {
        for x in RADIUS..side - RADIUS {
            let (mut sw, mut ma, mut mb) = (0.0, 0.0, 0.0);
            for (j, wy) in weights.iter().enumerate() {
                for (i, wx) in weights.iter().enumerate() {
                    let w = wy * wx;
                    let at = (y + j - RADIUS) * side + x + i - RADIUS;
                    sw += w;
                    ma += w * a[at];
                    mb += w * b[at];
                }
            }
            ma /= sw;
            mb /= sw;
            let (mut va, mut vb, mut cov) = (0.0, 0.0, 0.0);
            for (j, wy) in weights.iter().enumerate() {
                for (i, wx) in weights.iter().enumerate() {
                    let w = wy * wx / sw;
                    let at = (y + j - RADIUS) * side + x + i - RADIUS;
                    va += w * (a[at] - ma).powi(2);
                    vb += w * (b[at] - mb).powi(2);
                    cov += w * (a[at] - ma) * (b[at] - mb);
                }
            }
            total += ((2.0 * ma * mb + c1) * (2.0 * cov + c2))
                / ((ma * ma + mb * mb + c1) * (va + vb + c2));
            count += 1;
        }
    }
    total / count as f64
}

/// Pictures for S1.4's quality gate (02 §12), in the dark and the light
/// theme at 125 %: for each app a row of its icon at 24 DIP as Windows
/// draws it, then at 48 and at 64 DIP three ways: Windows' picture for that
/// size (A), its 256-pixel picture made smaller, as the bar does (B), and
/// its 256-pixel picture handed to the picture to scale as it draws (C).
/// Run with `VANTA_SHOTS=<folder> cargo test -p vanta --test icons
/// icon_shots -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn icon_shots() {
    let out =
        std::path::PathBuf::from(std::env::var("VANTA_SHOTS").expect("VANTA_SHOTS names a folder"));
    std::fs::create_dir_all(&out).unwrap();
    let _only = common::exclusive();
    let ui = Ui::new().unwrap();
    let apps = apps();
    let scale = 1.25f32;
    for theme in [Theme::Dark, Theme::Light] {
        let light = theme == Theme::Light;
        let window = Window::new(
            &ui,
            &WindowOptions {
                title: "vanta icon sheet",
                size: (500.0, 32.0 + 76.0 * apps.len() as f32),
                position: Some(common::offscreen()),
                quiet: true,
                theme,
                title_bar: None,
                scale: Some(scale),
                ..WindowOptions::default()
            },
        )
        .unwrap();
        let made: Rc<RefCell<Vec<Vec<Picture>>>> = Rc::default();
        let count = apps.len();
        let build: Build = {
            let made = Rc::clone(&made);
            Rc::new(move |b| {
                let column = b.tree().add(
                    Kind::Stack(Stack {
                        axis: Axis::Vertical,
                        gap: 12.0,
                        justify: Justify::Start,
                        align: Align::Start,
                        wrap: false,
                        line_gap: 0.0,
                    }),
                    Props::aligned(Align::Start, Align::Start),
                );
                let pad = b.tree().add(
                    Kind::Padding(Insets::all(16.0)),
                    Props::aligned(Align::Start, Align::Start),
                );
                b.tree().append(pad, column);
                let page = b.page();
                b.tree().append(page, pad);
                let mut rows = Vec::new();
                for _ in 0..count {
                    let row = b.tree().add(
                        Kind::Stack(Stack {
                            axis: Axis::Horizontal,
                            gap: 12.0,
                            justify: Justify::Start,
                            align: Align::Center,
                            wrap: false,
                            line_gap: 0.0,
                        }),
                        Props::aligned(Align::Start, Align::Start),
                    );
                    b.tree().append(column, row);
                    let mut pictures = Vec::new();
                    for size in [24.0, 48.0, 48.0, 48.0, 64.0, 64.0, 64.0] {
                        let cx = Rc::clone(b.cx());
                        let picture = Picture::new(&cx, b.tree(), size);
                        b.tree().append(row, picture.node());
                        b.still(picture.clone());
                        pictures.push(picture);
                    }
                    rows.push(pictures);
                }
                *made.borrow_mut() = rows;
                Ok(())
            })
        };
        let _view =
            View::new(&ui, &window, theme, Direction::Ltr, Words::default(), build).unwrap();
        let rows = made.borrow().clone();
        let give = |p: &Picture, icon: IconImage| {
            p.set_pixels(Some(Rc::new(Pixels {
                width: icon.width,
                height: icon.height,
                bgra: icon.bgra,
            })))
            .unwrap();
        };
        for (app, row) in apps.iter().zip(&rows) {
            let px = |dip: f32| (dip * scale).round() as u32;
            give(&row[0], icons::load_icon(app, px(24.0), light).unwrap());
            for (k, dip) in [(1, 48.0), (4, 64.0)] {
                give(&row[k], icons::load_icon(app, px(dip), light).unwrap());
                give(
                    &row[k + 1],
                    icons::load_icon_scaled(app, px(dip), light).unwrap(),
                );
                give(&row[k + 2], icons::load_icon(app, 256, light).unwrap());
            }
        }
        ui.run_until(|| false, Duration::from_millis(400)).unwrap();
        let shot = common::capture(window.hwnd().unwrap(), true).unwrap();
        let name = if light {
            "icons-light.bmp"
        } else {
            "icons-dark.bmp"
        };
        std::fs::write(out.join(name), shot.bmp()).unwrap();
        window.close();
    }
    let names: Vec<String> = apps
        .iter()
        .map(|a| {
            let last = a.rsplit('\\').next().unwrap();
            last.split('_').next().unwrap().to_owned()
        })
        .collect();
    std::fs::write(out.join("icons-rows.txt"), names.join("\n")).unwrap();
}
