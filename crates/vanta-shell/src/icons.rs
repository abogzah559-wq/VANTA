//! App icons at the exact pixel size the bar draws them (`04` S1.4). A port
//! of Muelle 0.1.34's `crates/muelle-shell/src/icons.rs` (MIT), with its
//! tests. VANTA's additions:
//! - one icon is read at a time, and asked for again while the shell says
//!   it is not ready (read side by side, some apps got no icon or the plain
//!   program's: S1.3);
//! - a shortcut's own icon is read from the file it names, and a shortcut
//!   that names a file no longer there gives no icon, so the app's own is
//!   drawn rather than Windows' blank page;
//! - a Store app that Start does not list (Edge's package here) takes its
//!   logo from its package's manifest, as Windows' taskbar draws it, and a
//!   Store app's logo fills the square it is drawn in;
//! - Windows' blank page is never an app's icon ([`is_blank_page`]);
//! - larger than Windows' taskbar draws them, an icon is the app's largest
//!   picture made smaller ([`load_icon_scaled`]): the frames and logos apps
//!   have for sizes near it are drawn apart, some of them larger.
#![allow(unsafe_code)]

use std::{fs, mem::size_of, path::Path};

use windows::{
    core::{Interface, GUID, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, PROPERTYKEY, SIZE, S_OK},
        Graphics::Gdi::{
            DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
            BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
        },
        Storage::Packaging::Appx::{
            AppxFactory, GetPackagePathByFullName, GetPackagesByPackageFamily, IAppxFactory,
        },
        System::Com::{
            CoCreateInstance, CoTaskMemFree, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
        },
        System::Environment::ExpandEnvironmentStringsW,
        UI::{
            Shell::{
                IShellItem, IShellItem2, IShellItemImageFactory, IShellLinkW,
                SHCreateItemFromParsingName, SHCreateStreamOnFileEx, SHDefExtractIconW,
                SHGetStockIconInfo, ShellLink, SHGSI_ICONLOCATION, SHSTOCKICONID, SHSTOCKICONINFO,
                SIID_APPLICATION, SIID_DOCNOASSOC, SIIGBF_ICONONLY,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    },
};

/// Why an icon could not be read.
#[derive(Debug)]
pub enum IconError {
    /// The shell could not make the icon of the item it names.
    Shell {
        name: String,
        source: windows::core::Error,
    },
    /// The icon's pixels could not be read.
    Pixels(String),
    /// Only Windows' blank page was found for it.
    Blank(String),
}

impl std::fmt::Display for IconError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shell { name, source } => {
                write!(f, "the shell could not make the icon of `{name}`: {source}")
            }
            Self::Pixels(name) => write!(f, "the pixels of the icon of `{name}` could not be read"),
            Self::Blank(name) => write!(f, "`{name}` has only Windows' blank page for an icon"),
        }
    }
}

impl std::error::Error for IconError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Shell { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// Square BGRA icon with premultiplied alpha and top-to-bottom rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IconImage {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

struct OwnedBitmap(HBITMAP);

impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        // SAFETY: This HBITMAP is owned by us (returned by GetImage or
        // GetIconInfo) and is not used afterward.
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

struct OwnedIcon(HICON);

impl Drop for OwnedIcon {
    fn drop(&mut self) {
        // SAFETY: This HICON is owned by us (extracted from a file) and is
        // not used afterward.
        unsafe {
            let _ = DestroyIcon(self.0);
        }
    }
}

/// The icon of `parsing_name` at `size` pixels made from its largest
/// picture (read at 256 pixels, as [`load_icon`] reads it) made smaller with
/// an area filter ([`crate::imagery::smaller`]): as sharp as an icon of that
/// size can be, `04` S1.4's measure, whatever frames or logos the app has
/// for sizes near it (they are drawn for small sizes, some larger than its
/// picture). The bar's icons larger than Windows' taskbar draws them.
pub fn load_icon_scaled(
    parsing_name: &str,
    size: u32,
    light: bool,
) -> Result<IconImage, IconError> {
    if size >= LARGEST {
        return load_icon(parsing_name, size, light);
    }
    let largest = load_icon(parsing_name, LARGEST, light)?;
    crate::imagery::smaller(&largest, size)
        .ok_or_else(|| IconError::Pixels(parsing_name.to_owned()))
}

/// The largest picture an icon has: Windows' icons stop at 256 pixels.
const LARGEST: u32 = 256;

/// The sizes of the frames Windows' icons have (`imageres.dll`'s blank
/// page among them), pixels.
const PAGE_FRAMES: [u32; 10] = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256];

/// One icon read at a time in the process: read side by side, the shell
/// answers some with "not ready", and then with the plain program's icon in
/// place of theirs (seen on the laptop, S1.3).
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The shell is not ready with it yet (winerror.h).
const E_PENDING: windows::core::HRESULT = windows::core::HRESULT(0x8000_000A_u32 as i32);

/// The icon of `parsing_name` (a program, a shortcut, a file, an app in
/// `shell:AppsFolder`) at `size` pixels square, as Windows' taskbar draws
/// it; `light` for a light taskbar, for which Store apps may have a logo of
/// their own. Requires COM on the calling thread.
pub fn load_icon(parsing_name: &str, size: u32, light: bool) -> Result<IconImage, IconError> {
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let icon = read_icon(parsing_name, size, light)?;
    if is_blank_page(&icon) {
        return Err(IconError::Blank(parsing_name.to_owned()));
    }
    Ok(icon)
}

fn read_icon(parsing_name: &str, size: u32, light: bool) -> Result<IconImage, IconError> {
    // A shortcut that names its icon gives that icon, read from its file;
    // when that file is gone, the shortcut has no icon to give.
    if crate::tracker::is_shortcut(parsing_name) {
        if let Some((file, index)) = link_icon_location(Path::new(parsing_name)) {
            return icon_at(&file, index, size)
                .ok_or_else(|| IconError::Pixels(format!("{file},{index}")));
        }
    }
    // A program's icon comes from its own resources, as on the taskbar. The
    // shell's image factory gives a blank page instead for some valid icons:
    // one whose small sizes are PNG images, as some Electron tools write.
    if crate::tracker::is_program(parsing_name) {
        if let Some(icon) = program_icon(parsing_name, size) {
            return Ok(icon);
        }
    }
    // A Store app's logo as its taskbar button shows it, without its tile.
    if let Some(icon) = packaged_icon(parsing_name, size, light, false) {
        return Ok(icon);
    }

    let shell_error = |source| IconError::Shell {
        name: parsing_name.to_owned(),
        source,
    };
    let side = size as i32;

    // SAFETY: The strings and structures passed to each call remain alive
    // for its duration; the bitmap is owned from here.
    let bitmap = unsafe {
        let factory: IShellItemImageFactory =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None).map_err(shell_error)?;
        OwnedBitmap(shell_image(&factory, side).map_err(shell_error)?)
    };

    let icon = read_pixels(&bitmap).ok_or_else(|| IconError::Pixels(parsing_name.to_owned()))?;
    // A Store app the shell draws as a blank page (Edge's package here,
    // which Start does not list): its small logo as drawn, as Windows 11's
    // taskbar draws its pin.
    if is_blank_page(&icon) {
        if let Some(logo) = packaged_icon(parsing_name, size, light, true) {
            return Ok(logo);
        }
    }
    Ok(icon)
}

/// The factory's icon at `side` pixels, asked for again while the shell
/// says it is not ready (up to a second).
///
/// # Safety
/// `factory` must be live; the caller owns the bitmap returned.
unsafe fn shell_image(
    factory: &IShellItemImageFactory,
    side: i32,
) -> windows::core::Result<HBITMAP> {
    let mut tries = 0;
    loop {
        // SAFETY: a live factory, as the caller promises.
        match unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_ICONONLY) } {
            Err(e) if e.code() == E_PENDING && tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            other => return other,
        }
    }
}

/// `System.Tile.SmallLogoPath`: a Store app's small logo, relative to its
/// package folder (`Assets\\AppList.png`).
const SMALL_LOGO: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x86d4_0b4d_9069_443c_819a_2a54_090d_ccec),
    pid: 2,
};
/// `System.Tile.Background`: the colour of a Store app's tile, `0xAABBGGRR`.
/// Windows' blue when the app has none ("transparent"): see [`tile_colour`].
const TILE_BACKGROUND: PROPERTYKEY = PROPERTYKEY {
    fmtid: SMALL_LOGO.fmtid,
    pid: 4,
};
/// `System.AppUserModel.PackageInstallPath`: a Store app's package folder.
const PACKAGE_FOLDER: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c_2855_9f79_4b39_a8d0_e1d4_2de1_d5f3),
    pid: 15,
};

/// A Store app's logo without the tile behind it, as its taskbar button
/// shows it: the package's `<logo>.targetsize-N_altform-unplated.png`
/// (`scale-N` on Windows 10), its `lightunplated` form on a light taskbar.
/// Windows 10's shell gives the Start tile instead, the logo on a square
/// of the app's colour.
///
/// A package without one gets, on Windows 10, its small logo as its taskbar
/// button also shows it: on the colour its manifest declares, or as drawn
/// when that is "transparent". Windows 11's shell already gives the small
/// logo. `None` otherwise; the shell's image is used then.
///
/// `drawn` when the shell has only a blank page for the app (Edge's
/// package on Windows 11 26300, which Start does not list): its small logo
/// as drawn, as Windows 11's taskbar draws its pin. When the folder the
/// shell names holds no such logo (Edge's names where Edge was before it
/// moved), the package's own folder, found from its family, and the logo
/// its manifest names are used.
fn packaged_icon(parsing_name: &str, size: u32, light: bool, drawn: bool) -> Option<IconImage> {
    let aumid = parsing_name.strip_prefix(crate::tracker::APPS_FOLDER)?;
    // SAFETY: Shell item and property reads; the strings are freed by the
    // helper below.
    let listed = unsafe {
        let item: windows::core::Result<IShellItem2> =
            SHCreateItemFromParsingName(&HSTRING::from(parsing_name), None);
        item.ok().and_then(|item| {
            Some((
                string_property(&item, &PACKAGE_FOLDER)?,
                string_property(&item, &SMALL_LOGO)?,
                item.GetUInt32(&TILE_BACKGROUND).ok(),
            ))
        })
    };
    let background = listed.as_ref().and_then(|(_, _, background)| *background);
    let (folder, logo, names) = listed
        .and_then(|(folder, logo, _)| logo_names(folder, &logo))
        .or_else(|| {
            let folder = package_folder(aumid)?;
            let logo = manifest_value(&folder, aumid, "Square44x44Logo")?;
            logo_names(folder, &logo)
        })?;
    let stem = logo.file_stem()?.to_str()?;
    let unplated = light
        .then(|| logo_file(&names, stem, Some("lightunplated"), size))
        .flatten()
        .or_else(|| logo_file(&names, stem, Some("unplated"), size));
    if let Some(chosen) = unplated {
        let bytes = fs::read(logo.with_file_name(chosen)).ok()?;
        return square(
            crate::imagery::decode_filling(&bytes, size, 4096 * 4096)?,
            size,
        );
    }
    let eleven = vanta_core::os::caps::Windows::this().is_11();
    if eleven && !drawn {
        return None;
    }
    let chosen = logo_file(&names, stem, None, size)?;
    let bytes = fs::read(logo.with_file_name(chosen)).ok()?;
    let mut image = square(
        crate::imagery::decode_filling(&bytes, size, 4096 * 4096)?,
        size,
    )?;
    if !eleven {
        let declared = manifest_value(&folder, aumid, "BackgroundColor");
        if let Some(color) = tile_colour(declared, background) {
            on_tile(&mut image, color);
        }
    }
    Some(image)
}

/// The package folder, the logo `logo` names in it and the files beside
/// that logo; `None` when none of them is a form of it.
fn logo_names(folder: String, logo: &str) -> Option<(String, std::path::PathBuf, Vec<String>)> {
    let logo = Path::new(&folder).join(logo);
    let names: Vec<String> = fs::read_dir(logo.parent()?)
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    let stem = format!("{}.", logo.file_stem()?.to_str()?.to_lowercase());
    names
        .iter()
        .any(|name| name.to_lowercase().starts_with(&stem))
        .then_some((folder, logo, names))
}

/// The colour to put a logo on: what the app's manifest declares (`declared`,
/// its `BackgroundColor`), as `0xAABBGGRR`. None for "transparent", or when
/// the manifest could not be read: the logo then shows as drawn. `shell` is
/// the tile colour Windows gives, for a colour named instead of written in
/// hex; it cannot tell "transparent", for which it gives Windows' blue.
fn tile_colour(declared: Option<String>, shell: Option<u32>) -> Option<u32> {
    let declared = declared?;
    if declared.eq_ignore_ascii_case("transparent") {
        return None;
    }
    let hex = declared.strip_prefix('#').filter(|hex| hex.len() == 6);
    match hex.and_then(|hex| u32::from_str_radix(hex, 16).ok()) {
        Some(rgb) => {
            let [blue, green, red, _] = rgb.to_le_bytes();
            Some(u32::from_le_bytes([red, green, blue, 255]))
        }
        None => shell,
    }
}

/// The folder of the package the app `aumid` belongs to, from its family
/// (`Name_PublisherId`, before the `!`): the first package of the family
/// installed for this user.
fn package_folder(aumid: &str) -> Option<String> {
    let family = HSTRING::from(aumid.split_once('!')?.0);
    let (mut count, mut length) = (0u32, 0u32);
    // SAFETY: The first call only reads the sizes; the second writes into
    // buffers of those sizes, which live through the call.
    unsafe {
        let asked = GetPackagesByPackageFamily(&family, &mut count, None, &mut length, None);
        if asked != ERROR_INSUFFICIENT_BUFFER || count == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); count as usize];
        let mut buffer = vec![0u16; length as usize];
        GetPackagesByPackageFamily(
            &family,
            &mut count,
            Some(names.as_mut_ptr()),
            &mut length,
            Some(PWSTR(buffer.as_mut_ptr())),
        )
        .ok()
        .ok()?;
        let full_name = PCWSTR(names.first()?.0);
        let mut path_length = 0u32;
        let _ = GetPackagePathByFullName(full_name, &mut path_length, None);
        let mut path = vec![0u16; path_length as usize];
        GetPackagePathByFullName(full_name, &mut path_length, Some(PWSTR(path.as_mut_ptr())))
            .ok()
            .ok()?;
        let end = path
            .iter()
            .position(|&unit| unit == 0)
            .unwrap_or(path.len());
        Some(String::from_utf16_lossy(&path[..end])).filter(|path| !path.is_empty())
    }
}

/// The value `name` (`BackgroundColor`, `Square44x44Logo`) that the
/// manifest in `folder` gives the app `aumid`.
fn manifest_value(folder: &str, aumid: &str, name: &str) -> Option<String> {
    let manifest = Path::new(folder).join("AppxManifest.xml");
    let app = aumid.rsplit_once('!')?.1;
    // SAFETY: Read-only COM calls on objects owned here; each string the
    // reader allocates is freed by `take`.
    unsafe {
        let take = |text: PWSTR| {
            let value = text.to_string().ok();
            CoTaskMemFree(Some(text.0.cast()));
            value
        };
        let factory: IAppxFactory =
            CoCreateInstance(&AppxFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = SHCreateStreamOnFileEx(
            &HSTRING::from(manifest.as_os_str()),
            STGM_READ.0,
            0,
            false,
            None,
        )
        .ok()?;
        let applications = factory
            .CreateManifestReader(&stream)
            .ok()?
            .GetApplications()
            .ok()?;
        let name = HSTRING::from(name);
        while applications.GetHasCurrent().ok()?.as_bool() {
            let application = applications.GetCurrent().ok()?;
            let id = take(application.GetAppUserModelId().ok()?)?;
            // The identity is `<family>!<app>`; the family's publisher part
            // is a hash the manifest does not write, so the app's own id
            // decides.
            if id.eq_ignore_ascii_case(aumid)
                || id
                    .rsplit_once('!')
                    .is_some_and(|(_, own)| own.eq_ignore_ascii_case(app))
            {
                return take(application.GetStringValue(&name).ok()?);
            }
            let _ = applications.MoveNext().ok()?;
        }
        None
    }
}

/// Of `names` (the files beside the logo), the form of the small logo `stem`
/// closest to `size`: a `targetsize-N` one (the smallest at least as large,
/// or else the largest), or else the largest `scale-N` one, or else the file
/// with neither. `altform` asks for a form without the tile ("unplated", or
/// "lightunplated" for a light taskbar), `None` for the logo drawn for it.
/// Windows 11 packages size their unplated logos by target, Windows 10's by
/// scale only.
fn logo_file<'a>(
    names: &'a [String],
    stem: &str,
    altform: Option<&str>,
    size: u32,
) -> Option<&'a String> {
    let stem = stem.to_lowercase();
    let ending = altform.map_or_else(|| ".png".to_owned(), |form| format!("_altform-{form}.png"));
    let qualified = |qualifier: &str| {
        let prefix = format!("{stem}.{qualifier}-");
        let ending = ending.as_str();
        names.iter().filter_map(move |name| {
            let value: u32 = name
                .to_lowercase()
                .strip_prefix(&prefix)?
                .strip_suffix(ending)?
                .parse()
                .ok()?;
            Some((value, name))
        })
    };
    let (larger, smaller): (Vec<_>, Vec<_>) =
        qualified("targetsize").partition(|(target, _)| *target >= size);
    larger
        .into_iter()
        .min_by_key(|(target, _)| *target)
        .or_else(|| smaller.into_iter().max_by_key(|(target, _)| *target))
        .or_else(|| qualified("scale").max_by_key(|(scale, _)| *scale))
        .map(|(_, name)| name)
        .or_else(|| {
            let plain = match altform {
                Some(form) => format!("{stem}.altform-{form}.png"),
                None => format!("{stem}.png"),
            };
            names.iter().find(|name| name.to_lowercase() == plain)
        })
}

/// `image` in a transparent square of `size` pixels, centred, when it is
/// smaller (a logo smaller than asked for, or not square): the bar draws
/// every icon in a square of that size, pixel for pixel.
fn square(image: IconImage, size: u32) -> Option<IconImage> {
    if image.width == size && image.height == size {
        return Some(image);
    }
    if image.width > size || image.height > size {
        return None;
    }
    let (left, top) = ((size - image.width) / 2, (size - image.height) / 2);
    let mut bgra = vec![0u8; (size * size * 4) as usize];
    for y in 0..image.height {
        let from = (y * image.width * 4) as usize;
        let to = (((y + top) * size + left) * 4) as usize;
        let row = (image.width * 4) as usize;
        bgra[to..to + row].copy_from_slice(&image.bgra[from..from + row]);
    }
    Some(IconImage {
        width: size,
        height: size,
        bgra,
    })
}

/// Puts `image` (premultiplied BGRA) on its tile's colour, `0xAABBGGRR`. A
/// colour without alpha ("transparent") leaves it as it is.
fn on_tile(image: &mut IconImage, color: u32) {
    let [red, green, blue, alpha] = color.to_le_bytes();
    if alpha == 0 {
        return;
    }
    let tile = [blue, green, red, alpha]
        .map(|channel| (u32::from(channel) * u32::from(alpha) / 255) as u8);
    for pixel in image.bgra.as_chunks_mut::<4>().0 {
        let cover = 255 - u32::from(pixel[3]);
        for (channel, under) in pixel.iter_mut().zip(tile) {
            *channel = (u32::from(*channel) + u32::from(under) * cover / 255) as u8;
        }
    }
}

/// A string property of a shell item.
///
/// # Safety
/// `item` must be a live shell item.
unsafe fn string_property(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    // SAFETY: The returned string is allocated by COM and freed here.
    unsafe {
        let value = item.GetString(key).ok()?;
        let text = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        text.filter(|text| !text.is_empty())
    }
}

/// The icon a shortcut names for itself (`file,index`, environment
/// variables expanded); `None` when it names none, and shows its target's.
/// Requires COM on the calling thread.
#[must_use]
pub fn link_icon_location(link: &Path) -> Option<(String, i32)> {
    // SAFETY: The shortcut is loaded into an object that lives through the
    // reads; the buffers outlive each call.
    unsafe {
        let shell_link: IShellLinkW =
            CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        shell_link
            .cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(link.as_os_str()), STGM_READ)
            .ok()?;
        let mut file = [0u16; 1024];
        let mut index = 0i32;
        shell_link.GetIconLocation(&mut file, &mut index).ok()?;
        let end = file.iter().position(|&unit| unit == 0).unwrap_or(0);
        if end == 0 {
            return None;
        }
        let mut expanded = [0u16; 1024];
        let written = ExpandEnvironmentStringsW(PCWSTR(file.as_ptr()), Some(&mut expanded));
        let file = if written as usize > 1 && written as usize <= expanded.len() {
            String::from_utf16_lossy(&expanded[..written as usize - 1])
        } else {
            String::from_utf16_lossy(&file[..end])
        };
        Some((file, index))
    }
}

/// The icon of a shell item (a file, a folder, a known folder) at `size`
/// pixels, as Explorer shows it.
#[must_use]
pub fn item_icon(item: &IShellItem, size: u32) -> Option<IconImage> {
    let side = size as i32;
    // SAFETY: The factory is the item's own; the bitmap is owned from here.
    let bitmap = unsafe {
        let factory: IShellItemImageFactory = item.cast().ok()?;
        OwnedBitmap(shell_image(&factory, side).ok()?)
    };
    read_pixels(&bitmap)
}

/// The first icon in a program's resources at `size` pixels; `None` when the
/// program has none, and the shell gives Windows' generic program icon.
fn program_icon(path: &str, size: u32) -> Option<IconImage> {
    icon_at(path, 0, size)
}

/// The icon at an icon location (`file,index`, as the registry writes them)
/// at `size` pixels. A negative `index` is a resource id, as in `DefaultIcon`.
pub fn load_icon_at(path: &str, index: i32, size: u32) -> Result<IconImage, IconError> {
    icon_at(path, index, size).ok_or_else(|| IconError::Pixels(format!("{path},{index}")))
}

fn icon_at(path: &str, index: i32, size: u32) -> Option<IconImage> {
    let mut icon = HICON::default();
    // SAFETY: The path lives for the call, which writes one icon handle we own.
    let result =
        unsafe { SHDefExtractIconW(&HSTRING::from(path), index, 0, Some(&mut icon), None, size) };
    // S_FALSE: the file has no icon.
    if result != S_OK || icon.is_invalid() {
        return None;
    }
    let icon = OwnedIcon(icon);
    icon_image(icon.0)
}

/// One of Windows' own icons (`SIID_*`) at `size` pixels.
fn stock_icon(id: SHSTOCKICONID, size: u32) -> Option<IconImage> {
    let mut info = SHSTOCKICONINFO {
        cbSize: size_of::<SHSTOCKICONINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` has the size its size field gives.
    unsafe { SHGetStockIconInfo(id, SHGSI_ICONLOCATION, &mut info) }.ok()?;
    let end = info.szPath.iter().position(|&unit| unit == 0).unwrap_or(0);
    let file = String::from_utf16_lossy(&info.szPath[..end]);
    icon_at(&file, info.iIcon, size)
}

/// Windows' generic program icon at `size` pixels: what the bar draws for
/// an app none of whose sources has an icon, never a blank page.
#[must_use]
pub fn generic_app_icon(size: u32) -> Option<IconImage> {
    let _one = ONE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    stock_icon(SIID_APPLICATION, size)
}

/// `true` when `icon` is Windows' blank page, the icon of a file it knows
/// nothing about, as the shell gives it for an item it cannot draw: within
/// two levels a channel on average of the page at the same size, as its
/// frame for that size or as any larger frame made smaller. The shell
/// draws it either way, and keeps what it drew: Edge's package here gave
/// the page from the 32-pixel frame at 24 pixels, from the 256-pixel one at
/// 64, and its logo at the other sizes.
#[must_use]
pub fn is_blank_page(icon: &IconImage) -> bool {
    thread_local! {
        static PAGES: std::cell::RefCell<Vec<IconImage>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    PAGES.with(|pages| {
        let mut pages = pages.borrow_mut();
        if !pages.iter().any(|page| page.width == icon.width) {
            let side = icon.width;
            let made = std::iter::once(stock_icon(SIID_DOCNOASSOC, side)).chain(
                PAGE_FRAMES
                    .iter()
                    .filter(|&&frame| frame > side)
                    .map(|&frame| {
                        stock_icon(SIID_DOCNOASSOC, frame)
                            .and_then(|page| crate::imagery::smaller(&page, side))
                    }),
            );
            pages.extend(made.flatten());
        }
        pages
            .iter()
            .filter(|page| page.width == icon.width)
            .any(|page| same_picture(page, icon))
    })
}

/// `true` when `a` and `b` are the same picture: as large, and within two
/// levels a channel on average.
fn same_picture(a: &IconImage, b: &IconImage) -> bool {
    if (a.width, a.height) != (b.width, b.height) || a.bgra.is_empty() {
        return false;
    }
    let difference: u64 = a
        .bgra
        .iter()
        .zip(&b.bgra)
        .map(|(x, y)| u64::from(x.abs_diff(*y)))
        .sum();
    difference <= 2 * a.bgra.len() as u64
}

/// The pixels of `icon`, premultiplied; `None` for a monochrome icon. The
/// caller keeps the icon and destroys it.
#[must_use]
pub fn icon_image(icon: HICON) -> Option<IconImage> {
    let mut info = ICONINFO::default();
    // SAFETY: The caller passes a valid icon; GetIconInfo creates two
    // bitmaps, owned below.
    unsafe { GetIconInfo(icon, &mut info) }.ok()?;
    let (color, mask) = (OwnedBitmap(info.hbmColor), OwnedBitmap(info.hbmMask));
    // A monochrome icon has no color bitmap: left to the shell.
    if color.0.is_invalid() {
        return None;
    }
    let (width, height, mut bgra) = read_bits(&color)?;
    if bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0) {
        premultiply(&mut bgra);
    } else {
        // An icon without alpha: its mask tells which pixels are transparent.
        let (_, _, mask) = read_bits(&mask)?;
        if mask.len() != bgra.len() {
            return None;
        }
        for (px, bit) in bgra
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(mask.as_chunks::<4>().0)
        {
            if bit[0] == 0 {
                px[3] = 255;
            } else {
                *px = [0; 4];
            }
        }
    }
    Some(IconImage {
        width,
        height,
        bgra,
    })
}

/// Icons keep straight alpha; the bar draws premultiplied pixels.
fn premultiply(bgra: &mut [u8]) {
    for px in bgra.as_chunks_mut::<4>().0 {
        let alpha = u16::from(px[3]);
        for channel in &mut px[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
}

fn read_pixels(bitmap: &OwnedBitmap) -> Option<IconImage> {
    let (width, height, mut bgra) = read_bits(bitmap)?;
    premultiplied(&mut bgra);
    Some(IconImage {
        width,
        height,
        bgra,
    })
}

/// Makes the shell's `bgra` premultiplied, as its bitmaps mostly are
/// already: an icon with no alpha at all (a legacy icon) is opaque; one
/// whose colours exceed their alpha was not premultiplied (VANTA's, from
/// the Overview's loader).
fn premultiplied(bgra: &mut [u8]) {
    let pixels = bgra.as_chunks_mut::<4>().0;
    if pixels.iter().all(|px| px[3] == 0) {
        pixels.iter_mut().for_each(|px| px[3] = 255);
    } else if pixels
        .iter()
        .any(|px| px[0] > px[3] || px[1] > px[3] || px[2] > px[3])
    {
        premultiply(bgra);
    }
}

/// The bitmap's pixels as 32-bit BGRA, rows from top to bottom.
fn read_bits(bitmap: &OwnedBitmap) -> Option<(u32, u32, Vec<u8>)> {
    let mut desc = BITMAP::default();
    // SAFETY: `desc` has the size specified in its size field.
    let written = unsafe {
        GetObjectW(
            bitmap.0.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut desc).cast()),
        )
    };
    if written == 0 || desc.bmWidth <= 0 || desc.bmHeight <= 0 {
        return None;
    }
    let (width, height) = (desc.bmWidth as u32, desc.bmHeight as u32);

    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: desc.bmWidth,
            // A negative height specifies top-down rows.
            biHeight: -desc.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (width * height * 4) as usize];
    // SAFETY: The buffer has `width * height * 4` bytes, the amount
    // GetDIBits writes at 32 bpp.
    let lines = unsafe {
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            bitmap.0,
            0,
            height,
            Some(bgra.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        lines
    };
    (lines != 0).then_some((width, height, bgra))
}

#[cfg(test)]
#[path = "icons/tests.rs"]
mod tests;
