//! Windows' accent colour, chosen by VANTA: left as Windows has it, taken
//! from the desktop background (and taken again when the background
//! changes), or one picked by hand.
//!
//! The colour is Windows' own setting, so everything that follows it does:
//! the taskbar and Start, switches and links in apps, and VANTA's looks that
//! use it (window borders, File Explorer's and Settings' wash). What Windows
//! had before VANTA's first change is kept and put back by "Reset
//! everything".

use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// As Windows has it: VANTA changes nothing.
    #[default]
    Windows,
    /// From the desktop background.
    Background,
    /// The colour in `colour`.
    Chosen,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub mode: Mode,
    /// "#RRGGBB", for `Mode::Chosen`.
    pub colour: String,
}

/// The colours offered by hand: hex and name.
pub const COLOURS: &[(&str, &str)] = &[
    ("#6B69D6", "Violet"),
    ("#0078D4", "Blue"),
    ("#0099BC", "Teal"),
    ("#10893E", "Green"),
    ("#FFB900", "Gold"),
    ("#F7630C", "Orange"),
    ("#E81123", "Red"),
    ("#E3008C", "Pink"),
    ("#7A7574", "Grey"),
];

pub fn parse(hex: &str) -> Option<[u8; 3]> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

fn to_hsl([r, g, b]: [u8; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-5);
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    } * 60.0;
    (h, s.min(1.0), l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h.rem_euclid(360.0) / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let u = |v: f32| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    [u(r), u(g), u(b)]
}

/// The colour a picture is mostly made of, as an accent: the hue most of
/// its coloured part has, at a strength and lightness that read well on
/// both dark and light surfaces. A picture with no colour to speak of
/// gives a quiet grey.
pub fn dominant(pixels: impl Iterator<Item = [u8; 3]>) -> [u8; 3] {
    const BUCKETS: usize = 36;
    // Per hue bucket: weight, and the weighted sums of the hue (as a
    // direction), the saturation and the lightness.
    let mut b = [(0f32, 0f32, 0f32, 0f32, 0f32); BUCKETS];
    for px in pixels {
        let (h, s, l) = to_hsl(px);
        if s < 0.2 || !(0.12..=0.9).contains(&l) {
            continue;
        }
        // Vivid, mid-light pixels say the most about a picture's colour.
        let w = s * (1.0 - (l - 0.5).abs());
        let slot = &mut b[((h / 360.0 * BUCKETS as f32) as usize).min(BUCKETS - 1)];
        let rad = h.to_radians();
        slot.0 += w;
        slot.1 += w * rad.cos();
        slot.2 += w * rad.sin();
        slot.3 += w * s;
        slot.4 += w * l;
    }
    // A bucket with its two neighbours: a hue spread over a border between
    // buckets is not lost to a narrower one.
    let joined = |i: usize| {
        let (p, n) = (b[(i + BUCKETS - 1) % BUCKETS], b[(i + 1) % BUCKETS]);
        let c = b[i];
        (
            c.0 + p.0 + n.0,
            c.1 + p.1 + n.1,
            c.2 + p.2 + n.2,
            c.3 + p.3 + n.3,
            c.4 + p.4 + n.4,
        )
    };
    let best = (0..BUCKETS)
        .map(joined)
        .max_by(|x, y| x.0.total_cmp(&y.0))
        .unwrap_or_default();
    if best.0 < 1e-3 {
        return [0x7A, 0x75, 0x74];
    }
    let hue = best.2.atan2(best.1).to_degrees().rem_euclid(360.0);
    let s = (best.3 / best.0).clamp(0.45, 0.8);
    let l = (best.4 / best.0).clamp(0.45, 0.58);
    from_hsl(hue, s, l)
}

/// The eight shades Windows keeps for an accent colour, lightest first
/// (three lighter, the colour, three darker), then the one it keeps for
/// contrast, left as it was.
pub fn palette(c: [u8; 3], contrast: [u8; 4]) -> [u8; 32] {
    let mix = |to: u8, t: f32| {
        let m = |v: u8| (f32::from(v) + (f32::from(to) - f32::from(v)) * t).round() as u8;
        [m(c[0]), m(c[1]), m(c[2]), 0]
    };
    let shades = [
        mix(255, 0.65),
        mix(255, 0.45),
        mix(255, 0.22),
        [c[0], c[1], c[2], 0],
        mix(0, 0.25),
        mix(0, 0.45),
        mix(0, 0.68),
        contrast,
    ];
    let mut out = [0u8; 32];
    for (i, s) in shades.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(s);
    }
    out
}

fn path() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join("accent.json"))
}

fn load() -> Saved {
    path()
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

static NOW: Mutex<Option<Saved>> = Mutex::new(None);
static EPOCH: AtomicU32 = AtomicU32::new(0);

/// What is chosen.
pub fn current() -> Saved {
    NOW.lock_safe().get_or_insert_with(load).clone()
}

/// Goes up when "Reset everything" changes the choice behind the page.
pub fn epoch() -> u32 {
    EPOCH.load(Ordering::Relaxed)
}

/// Chooses, keeps the choice and applies it.
pub fn set(saved: &Saved) {
    *NOW.lock_safe() = Some(saved.clone());
    if let (Some(p), Ok(text)) = (path(), serde_json::to_vec_pretty(saved)) {
        let _ = tzt_core::settings::write_whole(p, text);
    }
    let saved = saved.clone();
    std::thread::spawn(move || apply(&saved));
}

/// The colour Windows shows now.
pub fn showing() -> [u8; 3] {
    crate::window_look::accent_colour()
}

fn apply(saved: &Saved) {
    #[cfg(windows)]
    match saved.mode {
        Mode::Windows => win::give_back(),
        Mode::Chosen => {
            if let Some(c) = parse(&saved.colour) {
                win::write(c);
            }
        }
        Mode::Background => {
            if let Some(c) = win::from_background() {
                win::write(c);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = saved;
}

/// Windows' own accent colour back, as it was before VANTA changed it.
/// Part of "Reset everything".
pub fn reset() {
    *NOW.lock_safe() = Some(Saved::default());
    if let Some(p) = path() {
        let _ = std::fs::remove_file(p);
    }
    EPOCH.fetch_add(1, Ordering::Relaxed);
    #[cfg(windows)]
    win::give_back();
}

/// On VANTA's start: the choice applied, and the background watched while
/// the colour comes from it.
pub fn start() {
    let _ = std::thread::Builder::new().name("accent".into()).spawn(|| {
        #[cfg(windows)]
        win::run();
    });
}

#[cfg(windows)]
mod win {
    use super::{current, Mode};
    use std::collections::BTreeMap;
    use std::time::Duration;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_BINARY, REG_DWORD};
    use winreg::{RegKey, RegValue};

    const DWM: &str = r"Software\Microsoft\Windows\DWM";
    const ACCENT: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent";
    const DESKTOP: &str = r"Control Panel\Desktop";
    /// Every value VANTA writes: key and name.
    const VALUES: &[(&str, &str)] = &[
        (DWM, "AccentColor"),
        (DWM, "ColorizationColor"),
        (DWM, "ColorizationAfterglow"),
        (ACCENT, "AccentColorMenu"),
        (ACCENT, "StartColorMenu"),
        (ACCENT, "AccentPalette"),
        (DESKTOP, "AutoColorization"),
    ];

    /// A value as it was: its type and bytes, or nothing when it wasn't there.
    type Was = BTreeMap<String, Option<(u32, Vec<u8>)>>;

    fn was_file() -> Option<std::path::PathBuf> {
        crate::windows::aesthetics_page::data_dir().map(|d| d.join("accent-before.json"))
    }

    fn open(key: &str) -> Option<RegKey> {
        RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey_with_flags(key, KEY_READ | KEY_WRITE)
            .ok()
            .map(|(k, _)| k)
    }

    /// Keeps what Windows had, once: before VANTA's first change.
    fn keep_before() {
        let Some(file) = was_file() else { return };
        if file.exists() {
            return;
        }
        let mut was = Was::new();
        for (key, name) in VALUES {
            let value = open(key)
                .and_then(|k| k.get_raw_value(name).ok())
                .map(|v| (v.vtype as u32, v.bytes.to_vec()));
            was.insert(format!("{key}|{name}"), value);
        }
        if let Ok(text) = serde_json::to_vec(&was) {
            let _ = tzt_core::settings::write_whole(file, text);
        }
    }

    fn set_dword(key: &str, name: &str, v: u32) {
        if let Some(k) = open(key) {
            let _ = k.set_raw_value(
                name,
                &RegValue {
                    bytes: v.to_le_bytes().to_vec().into(),
                    vtype: REG_DWORD,
                },
            );
        }
    }

    /// Windows' accent colour becomes `c`.
    pub fn write(c: [u8; 3]) {
        keep_before();
        let [r, g, b] = c.map(u32::from);
        let abgr = 0xFF00_0000 | (b << 16) | (g << 8) | r;
        let argb = 0xC400_0000 | (r << 16) | (g << 8) | b;
        // Already this colour: nothing to write, nobody to tell.
        let same = open(DWM)
            .and_then(|k| k.get_value::<u32, _>("AccentColor").ok())
            .is_some_and(|v| v == abgr);
        if same {
            return;
        }
        set_dword(DESKTOP, "AutoColorization", 0);
        set_dword(DWM, "AccentColor", abgr);
        set_dword(DWM, "ColorizationColor", argb);
        set_dword(DWM, "ColorizationAfterglow", argb);
        set_dword(ACCENT, "AccentColorMenu", abgr);
        if let Some(k) = open(ACCENT) {
            let contrast = k
                .get_raw_value("AccentPalette")
                .ok()
                .and_then(|v| <[u8; 4]>::try_from(v.bytes.get(28..32)?).ok())
                .unwrap_or([0xF7, 0x63, 0x0C, 0]);
            let pal = super::palette(c, contrast);
            let _ = k.set_raw_value(
                "AccentPalette",
                &RegValue {
                    bytes: pal.to_vec().into(),
                    vtype: REG_BINARY,
                },
            );
            // Start's own shade: the second darker one.
            let d = &pal[20..23];
            let start =
                0xFF00_0000 | (u32::from(d[2]) << 16) | (u32::from(d[1]) << 8) | u32::from(d[0]);
            drop(k);
            set_dword(ACCENT, "StartColorMenu", start);
        }
        tell();
    }

    /// What Windows had before VANTA's first change, put back.
    pub fn give_back() {
        let Some(file) = was_file() else { return };
        let Some(was) = std::fs::read(&file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Was>(&b).ok())
        else {
            return;
        };
        for (id, value) in was {
            let Some((key, name)) = id.split_once('|') else {
                continue;
            };
            let Some(k) = open(key) else { continue };
            match value {
                Some((vtype, bytes)) => {
                    let vtype = match vtype {
                        3 => REG_BINARY,
                        _ => REG_DWORD,
                    };
                    let _ = k.set_raw_value(
                        name,
                        &RegValue {
                            bytes: bytes.into(),
                            vtype,
                        },
                    );
                }
                None => {
                    let _ = k.delete_value(name);
                }
            }
        }
        let _ = std::fs::remove_file(file);
        tell();
    }

    /// Tells Windows and every app the colours changed, as Settings does.
    #[allow(unsafe_code)]
    fn tell() {
        use windows::Win32::Foundation::{LPARAM, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_DWMCOLORIZATIONCOLORCHANGED,
            WM_SETTINGCHANGE,
        };
        let area: Vec<u16> = "ImmersiveColorSet".encode_utf16().chain(Some(0)).collect();
        // SAFETY: a NUL-terminated string of ours, alive for the calls.
        unsafe {
            crate::counters::count("windows: broadcast");
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                WPARAM(0),
                LPARAM(area.as_ptr() as isize),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
            crate::counters::count("windows: broadcast");
            let _ = SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_DWMCOLORIZATIONCOLORCHANGED,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                500,
                None,
            );
        }
    }

    /// The desktop background's file, as Windows names it.
    #[allow(unsafe_code)]
    fn background_file() -> Option<std::path::PathBuf> {
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETDESKWALLPAPER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        let mut buf = [0u16; 520];
        // SAFETY: the buffer and its length in characters.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETDESKWALLPAPER,
                buf.len() as u32,
                Some(buf.as_mut_ptr().cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        }
        .is_ok();
        let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
        let named = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..end]));
        if ok && end > 0 && named.is_file() {
            return Some(named);
        }
        // The copy Windows keeps of the picture it shows.
        let copy = std::path::PathBuf::from(std::env::var_os("APPDATA")?)
            .join(r"Microsoft\Windows\Themes\TranscodedWallpaper");
        copy.is_file().then_some(copy)
    }

    /// The background's file and when it was last written: a change of
    /// either is a new background.
    fn background_stamp() -> Option<(std::path::PathBuf, std::time::SystemTime)> {
        let file = background_file()?;
        let at = std::fs::metadata(&file).ok()?.modified().ok()?;
        Some((file, at))
    }

    pub fn from_background() -> Option<[u8; 3]> {
        let file = background_file()?;
        let bytes = std::fs::read(file).ok()?;
        let small = image::load_from_memory(&bytes)
            .ok()?
            .thumbnail(96, 96)
            .to_rgb8();
        Some(super::dominant(small.pixels().map(|p| p.0)))
    }

    /// Sleeps until Windows writes its copy of the background again (it
    /// does for every new background, a slide show's next picture too),
    /// then a moment more for the writing to end.
    #[allow(unsafe_code)]
    fn wait_for_a_new_background() {
        use windows::core::HSTRING;
        use windows::Win32::Storage::FileSystem::{
            FindCloseChangeNotification, FindFirstChangeNotificationW,
            FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        };
        use windows::Win32::System::Threading::{WaitForSingleObject, INFINITE};
        let waited = std::env::var_os("APPDATA").is_some_and(|appdata| {
            let dir = std::path::PathBuf::from(appdata).join(r"Microsoft\Windows\Themes");
            // SAFETY: a change notice opened on a folder, waited on once
            // and closed.
            unsafe {
                FindFirstChangeNotificationW(
                    &HSTRING::from(dir.as_os_str()),
                    true,
                    FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE,
                )
                .is_ok_and(|h| {
                    WaitForSingleObject(h, INFINITE);
                    let _ = FindCloseChangeNotification(h);
                    true
                })
            }
        });
        // No folder to wait on: a slow look instead of a busy loop.
        std::thread::sleep(Duration::from_secs(if waited { 1 } else { 300 }));
    }

    pub fn run() {
        // A choice from an earlier run, applied again (Windows may have
        // been given another colour meanwhile).
        super::apply(&current());
        let mut seen = background_stamp();
        loop {
            wait_for_a_new_background();
            if current().mode != Mode::Background {
                seen = None;
                continue;
            }
            let now = background_stamp();
            if now != seen {
                seen = now;
                if let Some(c) = from_background() {
                    write(c);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_of_one_colour_gives_that_hue() {
        let blue = dominant(std::iter::repeat_n([20, 60, 200], 500));
        let (h, _, _) = to_hsl(blue);
        assert!((215.0..235.0).contains(&h), "{h}");
    }

    #[test]
    fn the_coloured_part_wins_over_grey_black_and_white() {
        let pixels = std::iter::repeat_n([128, 128, 128], 600)
            .chain(std::iter::repeat_n([5, 5, 5], 600))
            .chain(std::iter::repeat_n([250, 250, 250], 600))
            .chain(std::iter::repeat_n([200, 40, 40], 80));
        let (h, s, _) = to_hsl(dominant(pixels));
        assert!(!(15.0..=345.0).contains(&h), "{h}");
        assert!(s >= 0.44, "{s}");
    }

    #[test]
    fn a_picture_with_no_colour_gives_grey() {
        let c = dominant(std::iter::repeat_n([90, 90, 90], 300));
        let (_, s, _) = to_hsl(c);
        assert!(s < 0.1);
        assert_eq!(dominant(std::iter::empty()), c);
    }

    #[test]
    fn the_accent_is_never_too_dark_or_too_pale() {
        for px in [[10, 10, 60], [230, 230, 255], [60, 5, 5]] {
            let (_, s, l) = to_hsl(dominant(std::iter::repeat_n(px, 100)));
            // A nearly black or nearly white picture has no colour to give.
            if s > 0.1 {
                assert!((0.44..=0.59).contains(&l), "{px:?}: {l}");
            }
        }
    }

    #[test]
    fn the_palette_goes_from_light_to_dark_around_the_colour() {
        let p = palette([0x00, 0x78, 0xD4], [1, 2, 3, 4]);
        assert_eq!(&p[12..16], &[0x00, 0x78, 0xD4, 0]);
        assert_eq!(&p[28..32], &[1, 2, 3, 4]);
        let light =
            |i: usize| u32::from(p[i * 4]) + u32::from(p[i * 4 + 1]) + u32::from(p[i * 4 + 2]);
        for i in 0..6 {
            assert!(light(i) > light(i + 1), "shade {i}");
        }
    }

    #[test]
    fn colours_by_hand_are_all_readable() {
        for (hex, _) in COLOURS {
            assert!(parse(hex).is_some(), "{hex}");
        }
        assert_eq!(parse("#0078D4"), Some([0x00, 0x78, 0xD4]));
        assert_eq!(parse("0078D4"), None);
        let back = from_hsl(210.0, 0.5, 0.5);
        let (h, _, _) = to_hsl(back);
        assert!((h - 210.0).abs() < 2.0);
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(256))]

        /// Whatever a picture is made of, the accent taken from it reads on
        /// dark and on light: never nearly black, never nearly white.
        #[test]
        fn any_picture_gives_an_accent_that_reads(
            pixels in proptest::collection::vec(proptest::array::uniform3(0u8..=255), 0..200),
        ) {
            let (_, _, l) = to_hsl(dominant(pixels.into_iter()));
            proptest::prop_assert!((0.43..=0.60).contains(&l), "{l}");
        }

        /// A colour written the way the page writes it is read back as it was.
        #[test]
        fn a_written_colour_is_read_back(c in proptest::array::uniform3(0u8..=255)) {
            let hex = format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
            proptest::prop_assert_eq!(parse(&hex), Some(c));
            proptest::prop_assert_eq!(parse(&hex.to_lowercase()), Some(c));
        }

        /// No text makes reading a colour fail.
        #[test]
        fn reading_a_colour_takes_any_text(text in "\\PC{0,12}") {
            let _ = parse(&text);
        }

        /// A colour goes to hue, strength and lightness and comes back.
        #[test]
        fn a_colour_survives_the_way_there_and_back(c in proptest::array::uniform3(0u8..=255)) {
            let (h, s, l) = to_hsl(c);
            let back = from_hsl(h, s, l);
            for i in 0..3 {
                proptest::prop_assert!((i32::from(back[i]) - i32::from(c[i])).abs() <= 2, "{c:?} {back:?}");
            }
        }

        /// The shades run from light to dark with the colour itself fourth,
        /// and the contrast colour is left as it was.
        #[test]
        fn the_shades_never_go_the_wrong_way(
            c in proptest::array::uniform3(0u8..=255),
            contrast in proptest::array::uniform4(0u8..=255),
        ) {
            let p = palette(c, contrast);
            proptest::prop_assert_eq!(&p[12..16], &[c[0], c[1], c[2], 0][..]);
            proptest::prop_assert_eq!(&p[28..32], &contrast[..]);
            let light = |i: usize| p[i * 4..i * 4 + 3].iter().map(|v| u32::from(*v)).sum::<u32>();
            for i in 0..6 {
                proptest::prop_assert!(light(i) >= light(i + 1), "shade {i}");
            }
        }
    }
}
