//! `04` S1.4's measure: at icon sizes 48 and 64 DIP, at each scale, an
//! app's icon as the bar reads it at sizes above Windows' taskbar one is as
//! sharp as its 256-pixel source made smaller (SSIM >= 0.97, over a dark
//! and a light bar), and no app's icon is Windows' blank page. The drawn
//! icon is measured on the screen by `apps/vanta/tests/bar.rs`. Reads the icons of programs Windows ships and of
//! the Store apps installed; an app this Windows does not have is left out.
#![cfg(windows)]
#![allow(unsafe_code)]

use vanta_shell::icons::{self, IconImage};
use vanta_shell::imagery;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

/// The apps measured: programs on every Windows, File Explorer and Store
/// apps as the bar names them.
fn apps() -> Vec<String> {
    let windir = std::env::var("WINDIR").unwrap();
    let mut apps: Vec<String> = [
        "explorer.exe",
        r"System32\notepad.exe",
        r"System32\charmap.exe",
        r"System32\msinfo32.exe",
        r"System32\cmd.exe",
        r"System32\taskmgr.exe",
        r"System32\regedit.exe",
        r"System32\mmc.exe",
        r"System32\dxdiag.exe",
        r"System32\control.exe",
    ]
    .iter()
    .map(|p| format!(r"{windir}\{p}"))
    .filter(|p| std::path::Path::new(p).exists())
    .collect();
    apps.extend(
        [
            "Microsoft.Windows.Explorer",
            "Microsoft.WindowsStore_8wekyb3d8bbwe!App",
            "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App",
            "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel",
            "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App",
            "Microsoft.Paint_8wekyb3d8bbwe!App",
            "Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App",
        ]
        .iter()
        .map(|aumid| format!(r"shell:AppsFolder\{aumid}"))
        .filter(|id| vanta_shell::pins::app_exists(id)),
    );
    apps
}

#[test]
fn icons_at_48_and_64_dip_are_as_sharp_as_their_256_pixel_source() {
    // SAFETY: this test's thread; paired at the end.
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let mut worst = (1.0f64, String::new());
    let mut measured = 0;
    let mut report = String::new();
    for app in apps() {
        let source = icons::load_icon(&app, 256, false)
            .unwrap_or_else(|e| panic!("{app} has no 256-pixel picture: {e}"));
        assert!(!icons::is_blank_page(&source), "{app}");
        for dip in [48.0f32, 64.0] {
            for scale in [1.0f32, 1.25, 1.5] {
                let px = (dip * scale).round() as u32;
                let icon = icons::load_icon_scaled(&app, px, false)
                    .unwrap_or_else(|e| panic!("{app} at {px} px: {e}"));
                assert_eq!((icon.width, icon.height), (px, px), "{app}");
                assert!(!icons::is_blank_page(&icon), "{app} at {px} px");
                let reference = imagery::smaller(&source, px).unwrap();
                let s = sharpness(&icon, &reference);
                // Windows' own picture for that size, for the record: its
                // frames and logos for some sizes are drawn apart.
                let own = icons::load_icon(&app, px, false)
                    .map(|own| format!("{:.4}", sharpness(&own, &reference)))
                    .unwrap_or_else(|e| e.to_string());
                report.push_str(&format!(
                    "{app} {dip} DIP x{scale} = {px} px: SSIM {s:.4} (Windows' picture for {px} px: {own})\n"
                ));
                measured += 1;
                if s < worst.0 {
                    worst = (s, format!("{app} at {px} px"));
                }
            }
        }
    }
    // SAFETY: pairs the CoInitializeEx above.
    unsafe { CoUninitialize() };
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

/// SSIM of two icons of one size over a dark and over a light bar, the
/// lower.
fn sharpness(a: &IconImage, b: &IconImage) -> f64 {
    [DARK, LIGHT]
        .into_iter()
        .map(|bar| ssim(&luma(a, bar), &luma(b, bar), a.width as usize))
        .fold(f64::INFINITY, f64::min)
}

/// The bar's colours under an icon: Windows 11's dark and light taskbar.
const DARK: [f64; 3] = [32.0, 32.0, 32.0];
const LIGHT: [f64; 3] = [243.0, 243.0, 243.0];

/// The luminance of `icon` (premultiplied BGRA) over `bar`.
fn luma(icon: &IconImage, bar: [f64; 3]) -> Vec<f64> {
    icon.bgra
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let cover = 1.0 - f64::from(p[3]) / 255.0;
            let [b, g, r] = [0, 1, 2].map(|i| f64::from(p[i]) + bar[2 - i] * cover);
            0.299 * r + 0.587 * g + 0.114 * b
        })
        .collect()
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

#[test]
fn ssim_of_a_picture_with_itself_is_one_and_falls_with_blur() {
    let side = 32;
    let sharp: Vec<f64> = (0..side * side)
        .map(|i| if (i % side) / 4 % 2 == 0 { 0.0 } else { 255.0 })
        .collect();
    assert!((ssim(&sharp, &sharp, side) - 1.0).abs() < 1e-9);
    let blurred: Vec<f64> = (0..side * side)
        .map(|i| {
            let x = i % side;
            let near = [x.saturating_sub(1), x, (x + 1).min(side - 1)];
            near.iter().map(|&n| sharp[i - x + n]).sum::<f64>() / 3.0
        })
        .collect();
    let s = ssim(&sharp, &blurred, side);
    assert!(s < 0.97, "{s}");
}
