use super::*;

/// COM on this test's thread while it lives.
struct Com;

impl Com {
    fn new() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: this test's own thread; undone by Drop.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: pairs the CoInitializeEx above on the same thread.
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
}

#[test]
fn the_unplated_logo_closest_to_the_size_is_chosen() {
    let names: Vec<String> = [
        "AppList.png",
        "AppList.scale-200.png",
        "AppList.targetsize-16_altform-unplated.png",
        "AppList.targetsize-48_altform-unplated.png",
        "AppList.targetsize-256_altform-unplated.png",
        "AppList.targetsize-256_altform-unplated_contrast-black.png",
        "AppList.targetsize-48_altform-lightunplated.png",
        "applist.targetsize-96_altform-unplated.png",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let pick =
        |form: &str, size: u32| logo_file(&names, "AppList", Some(form), size).map(String::as_str);
    // The smallest at least as large; names compare without case.
    assert_eq!(
        pick("unplated", 64),
        Some("applist.targetsize-96_altform-unplated.png")
    );
    assert_eq!(
        pick("unplated", 48),
        Some("AppList.targetsize-48_altform-unplated.png")
    );
    // None large enough: the largest; contrast variants never.
    assert_eq!(
        pick("unplated", 512),
        Some("AppList.targetsize-256_altform-unplated.png")
    );
    assert_eq!(
        pick("lightunplated", 96),
        Some("AppList.targetsize-48_altform-lightunplated.png")
    );
    // A package without that form: the shell's image instead.
    assert_eq!(logo_file(&names, "Other", Some("unplated"), 48), None);
}

#[test]
fn windows_10_unplated_logos_sized_by_scale_are_found() {
    // Settings on Windows 10: no targetsize form at all.
    let names: Vec<String> = [
        "logo.png",
        "logo.altform-unplated.png",
        "logo.contrast-black_scale-400.png",
        "logo.scale-100.png",
        "logo.scale-400.png",
        "logo.scale-100_altform-unplated.png",
        "logo.scale-400_altform-unplated.png",
        "logo.scale-100_altform-lightunplated.png",
        "logo.scale-400_altform-lightunplated.png",
    ]
    .map(String::from)
    .to_vec();
    fn pick<'a>(names: &'a [String], form: Option<&str>) -> Option<&'a str> {
        logo_file(names, "logo", form, 48).map(String::as_str)
    }
    assert_eq!(
        pick(&names, Some("unplated")),
        Some("logo.scale-400_altform-unplated.png")
    );
    assert_eq!(
        pick(&names, Some("lightunplated")),
        Some("logo.scale-400_altform-lightunplated.png")
    );
    // The plated logo never takes an unplated or high-contrast form.
    assert_eq!(pick(&names, None), Some("logo.scale-400.png"));
    // Neither sized: the form's own file.
    assert_eq!(
        pick(&names[..2], Some("unplated")),
        Some("logo.altform-unplated.png")
    );
}

#[test]
fn the_plated_small_logo_closest_to_the_size_is_chosen() {
    let names: Vec<String> = [
        "Square44x44Logo.scale-100.png",
        "Square44x44Logo.scale-200.png",
        "Square44x44Logo.targetsize-24.png",
        "Square44x44Logo.targetsize-48.png",
        "Square44x44Logo.targetsize-256_altform-unplated.png",
        "Square150x150Logo.scale-200.png",
    ]
    .map(String::from)
    .to_vec();
    let pick = |names: &[String], size| {
        logo_file(names, "Square44x44Logo", None, size).map(|name| name.as_str().to_owned())
    };
    assert_eq!(
        pick(&names, 40).as_deref(),
        Some("Square44x44Logo.targetsize-48.png")
    );
    assert_eq!(
        pick(&names, 96).as_deref(),
        Some("Square44x44Logo.targetsize-48.png")
    );
    let scaled = &names[..2];
    assert_eq!(
        pick(scaled, 48).as_deref(),
        Some("Square44x44Logo.scale-200.png")
    );
    let plain = ["square44x44logo.png".to_owned()];
    assert_eq!(pick(&plain, 48).as_deref(), Some("square44x44logo.png"));
    assert_eq!(pick(&names[5..], 48), None);
}

#[test]
fn a_logo_goes_on_its_tile_colour_unless_it_is_transparent() {
    // An opaque white pixel, a transparent one, a half-covered red one.
    let logo = IconImage {
        width: 3,
        height: 1,
        bgra: vec![255, 255, 255, 255, 0, 0, 0, 0, 0, 0, 128, 128],
    };
    let mut tiled = logo.clone();
    // #0078D4, as Windows stores it.
    on_tile(&mut tiled, 0xFFD4_7800);
    assert_eq!(
        tiled.bgra,
        vec![255, 255, 255, 255, 212, 120, 0, 255, 105, 59, 128, 255]
    );
    let mut clear = logo.clone();
    on_tile(&mut clear, 0x00D4_7800);
    assert_eq!(clear.bgra, logo.bgra);
}

#[test]
fn only_a_declared_colour_puts_a_logo_on_a_tile() {
    // Windows gives its blue for every app without a colour of its own.
    let shell = Some(0xFFD4_7800);
    assert_eq!(tile_colour(Some("transparent".into()), shell), None);
    assert_eq!(tile_colour(Some("Transparent".into()), shell), None);
    assert_eq!(tile_colour(None, shell), None);
    assert_eq!(
        tile_colour(Some("#2D7D9A".into()), shell),
        Some(0xFF9A_7D2D)
    );
    // A named colour: the shell has resolved it.
    assert_eq!(
        tile_colour(Some("dimGray".into()), Some(0xFF69_6969)),
        Some(0xFF69_6969)
    );
}

#[test]
fn a_smaller_logo_is_centred_in_its_square() {
    let logo = IconImage {
        width: 2,
        height: 1,
        bgra: vec![1, 2, 3, 255, 4, 5, 6, 255],
    };
    let squared = square(logo.clone(), 4).unwrap();
    assert_eq!((squared.width, squared.height), (4, 4));
    // Row 1 (top (4 - 1) / 2), columns 1 and 2.
    assert_eq!(&squared.bgra[(4 + 1) * 4..(4 + 3) * 4], &logo.bgra[..]);
    assert_eq!(squared.bgra.iter().filter(|&&b| b == 255).count(), 2);
    // Already square at that size: as it is; larger: not drawn.
    let exact = IconImage {
        width: 1,
        height: 1,
        bgra: vec![9, 9, 9, 255],
    };
    assert_eq!(square(exact.clone(), 1), Some(exact.clone()));
    assert_eq!(square(logo, 1), None);
}

#[test]
fn pictures_are_the_same_within_two_levels_on_average() {
    let a = IconImage {
        width: 1,
        height: 1,
        bgra: vec![100, 100, 100, 255],
    };
    let mut near = a.clone();
    near.bgra[0] = 108;
    let mut far = a.clone();
    far.bgra[0] = 109;
    assert!(same_picture(&a, &near));
    assert!(!same_picture(&a, &far));
    let other_size = IconImage {
        width: 2,
        height: 1,
        bgra: vec![100; 8],
    };
    assert!(!same_picture(&a, &other_size));
}

#[test]
fn the_shell_s_pixels_end_premultiplied() {
    // No alpha at all: opaque.
    let mut a = vec![10, 20, 30, 0, 40, 50, 60, 0];
    premultiplied(&mut a);
    assert_eq!(a, vec![10, 20, 30, 255, 40, 50, 60, 255]);
    // Colours over their alpha: multiplied.
    let mut b = vec![200, 100, 50, 128];
    premultiplied(&mut b);
    assert_eq!(b, vec![100, 50, 25, 128]);
    // Premultiplied already: as it was.
    let mut c = vec![60, 30, 10, 128];
    premultiplied(&mut c);
    assert_eq!(c, vec![60, 30, 10, 128]);
}

#[test]
fn premultiply_should_scale_colors_by_alpha() {
    let mut bgra = [200, 100, 50, 128, 10, 20, 30, 255, 90, 90, 90, 0];
    premultiply(&mut bgra);
    assert_eq!(bgra, [100, 50, 25, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
}

/// Read-only: two of Windows' own apps, one with a colour, one without.
#[test]
#[ignore = "reads installed Store packages"]
fn native_the_manifest_tells_a_colour_from_transparent() {
    let _com = Com::new();
    let declared = |aumid: &str| {
        let name = format!("{}{aumid}", crate::tracker::APPS_FOLDER);
        // SAFETY: Shell item and property reads.
        let folder = unsafe {
            let item: IShellItem2 = SHCreateItemFromParsingName(&HSTRING::from(name), None).ok()?;
            string_property(&item, &PACKAGE_FOLDER)?
        };
        manifest_value(&folder, aumid, "BackgroundColor")
    };
    assert_eq!(
        declared("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App").as_deref(),
        Some("#0078D4")
    );
    assert_eq!(
        declared("Microsoft.WindowsStore_8wekyb3d8bbwe!App").as_deref(),
        Some("transparent")
    );
}

#[test]
#[ignore = "Reads a real program's icon; run explicitly"]
fn program_icon_should_read_an_exe_icon_with_alpha() {
    let notepad = format!(
        r"{}\System32\notepad.exe",
        std::env::var("WINDIR").unwrap_or_default()
    );
    let icon = program_icon(&notepad, 256);
    assert_eq!(
        icon.as_ref().map(|icon| (icon.width, icon.height)),
        Some((256, 256))
    );
    assert!(icon.is_some_and(|icon| icon.bgra.as_chunks::<4>().0.iter().any(|px| px[3] == 0)));
}

/// A shortcut written with `icon` as its icon location (`None`: none),
/// opening `target`.
fn shortcut(at: &Path, target: &str, icon: Option<(&str, i32)>) {
    // SAFETY: COM objects owned here; the strings outlive each call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
        link.SetPath(&HSTRING::from(target)).unwrap();
        if let Some((file, index)) = icon {
            link.SetIconLocation(&HSTRING::from(file), index).unwrap();
        }
        link.cast::<IPersistFile>()
            .unwrap()
            .Save(&HSTRING::from(at.as_os_str()), true)
            .unwrap();
    }
}

#[test]
fn windows_blank_page_is_never_an_icon() {
    let _com = Com::new();
    for size in [16, 24, 30, 60, 64, 80] {
        let page = stock_icon(SIID_DOCNOASSOC, size).expect("Windows' blank page");
        assert!(is_blank_page(&page), "{size} px");
        // As the shell draws it at some sizes: a larger frame made
        // smaller.
        for frame in [32, 48, 256].into_iter().filter(|&f| f > size) {
            let larger = stock_icon(SIID_DOCNOASSOC, frame).unwrap();
            let smaller = crate::imagery::smaller(&larger, size).unwrap();
            assert!(is_blank_page(&smaller), "{size} px from {frame}");
        }
        let program = stock_icon(SIID_APPLICATION, size).expect("Windows' program icon");
        assert!(!is_blank_page(&program), "{size} px");
        assert_eq!(generic_app_icon(size).map(|i| i.width), Some(size));
    }
    // A file of a kind Windows does not know: the shell draws the page,
    // which is not taken for its icon.
    let dir = std::env::temp_dir().join(format!("vanta-icons-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let unknown = dir.join("plain.vantaunknownkind");
    fs::write(&unknown, b"x").unwrap();
    let got = load_icon(&unknown.to_string_lossy(), 30, false);
    let _ = fs::remove_dir_all(&dir);
    assert!(matches!(got, Err(IconError::Blank(_))), "{got:?}");
}

#[test]
fn a_shortcut_draws_the_icon_it_names_and_none_once_that_file_is_gone() {
    let _com = Com::new();
    let dir = std::env::temp_dir().join(format!("vanta-links-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let windir = std::env::var("WINDIR").unwrap();
    let notepad = format!(r"{windir}\System32\notepad.exe");
    let charmap = format!(r"{windir}\System32\charmap.exe");
    // A copy of Character Map's icon file stands for an icon VANTA made.
    let made = dir.join("made.exe");
    fs::copy(&charmap, &made).unwrap();
    let dressed = dir.join("Notepad dressed.lnk");
    shortcut(&dressed, &notepad, Some((&made.to_string_lossy(), 0)));
    let own = dir.join("Notepad.lnk");
    shortcut(&own, &notepad, None);
    assert_eq!(
        link_icon_location(&dressed).map(|(f, i)| (f.to_lowercase(), i)),
        Some((made.to_string_lossy().to_lowercase(), 0))
    );
    assert_eq!(link_icon_location(&own), None);
    let at = |link: &Path| load_icon(&link.to_string_lossy(), 30, false);
    let charmap_icon = program_icon(&charmap, 30).unwrap();
    assert_eq!(at(&dressed).unwrap(), charmap_icon);
    assert!(!is_blank_page(&at(&own).unwrap()));
    // The file it names is gone (0.1.0's white page): no icon from it.
    fs::remove_file(&made).unwrap();
    let gone = at(&dressed);
    let _ = fs::remove_dir_all(&dir);
    assert!(gone.is_err(), "{gone:?}");
}

/// Edge as Windows 11 26300 installs it: a package Start does not list
/// (`AppListEntry="none"`), pinned to the taskbar by its identity. Its logo
/// comes from its package, never the blank page (S1.3 found it).
#[test]
#[ignore = "reads Edge's package where it is installed so (the laptop)"]
fn native_a_store_app_start_does_not_list_takes_its_logo() {
    let _com = Com::new();
    let edge = "shell:AppsFolder\\Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App";
    let folder =
        package_folder("Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App").expect("Edge's package");
    assert_eq!(
        manifest_value(
            &folder,
            "Microsoft.MicrosoftEdge.Stable_8wekyb3d8bbwe!App",
            "Square44x44Logo"
        )
        .as_deref(),
        Some("SmallLogo.png")
    );
    for size in [24, 30, 32, 36, 48, 60, 64, 72, 80, 96] {
        let icon = load_icon(edge, size, false).expect("Edge's logo");
        assert_eq!((icon.width, icon.height), (size, size));
        assert!(!is_blank_page(&icon));
        // Drawn as it is, not on a tile: the corners stay clear.
        assert_eq!(icon.bgra[3], 0);
    }
}
