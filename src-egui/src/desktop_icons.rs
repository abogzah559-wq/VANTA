//! The apps on the desktop (and, if wanted, pinned to the taskbar) and
//! their icons: each shortcut's own icon is kept once, then VANTA's look for
//! it (from `icon_looks`, or a picture the user chose) is written as an
//! `.ico` file and the shortcut is pointed at it. "Original" points it back
//! where it pointed before.
#![allow(unsafe_code)] // Win32 COM below.

use crate::glyph_icon::{self, Glyph};
use crate::icon_looks::{self, Look, Mode};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// What one app wears.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub enum Choice {
    /// The look chosen for every app.
    #[default]
    Follow,
    /// Its own look.
    Look(Look),
    /// A picture the user chose (path of an `.ico` or a picture).
    Picture(String),
    /// A shape from the icon library, coloured.
    Glyph(Glyph),
}

/// The choices, kept in VANTA's data folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Saved {
    pub look: Look,
    /// The look follows Windows: the apps' own icons in light mode, Dark in
    /// dark mode (`look` is then not used).
    pub auto: bool,
    /// By the shortcut's path.
    pub apps: BTreeMap<String, Choice>,
    /// The apps pinned to the taskbar take the looks too.
    pub taskbar: bool,
}

/// How a shortcut pointed at its icon before VANTA changed it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Before {
    icon: String,
    index: i32,
}

/// An app found on the desktop or the taskbar.
pub struct App {
    /// The shortcut's path: the key for its choice.
    pub key: String,
    pub name: String,
    /// On the shared desktop (every user's): changing it needs an
    /// administrator, so it is left as it is.
    pub locked: bool,
    pub on_taskbar: bool,
    /// Its own icon, 256 pixels.
    pub icon: RgbaImage,
}

impl Saved {
    pub fn load() -> Saved {
        file("apps-look.json")
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(p) = file("apps-look.json") {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(p, serde_json::to_vec_pretty(self).unwrap_or_default());
        }
    }

    /// The look `app` takes: `None` for its own icon.
    pub fn picture_for(&self, app: &App) -> Option<RgbaImage> {
        match self.apps.get(&app.key).unwrap_or(&Choice::Follow) {
            Choice::Follow => self.styled(&app.icon, &self.look_now()),
            Choice::Look(l) => self.styled(&app.icon, l),
            Choice::Picture(p) => icon_looks::load_picture(Path::new(p)),
            // A shape that was never fetched leaves the app its own icon.
            Choice::Glyph(g) => crate::iconify::kept_svg(&g.icon)
                .and_then(|svg| glyph_icon::picture(&svg, g, self.dark(), 256)),
        }
    }

    /// The look for every app right now: the one chosen, or with `auto`
    /// the one Windows' mode asks for.
    pub fn look_now(&self) -> Look {
        if self.auto {
            auto_look(&self.look, crate::win32_dark_mode::is_system_dark_mode())
        } else {
            self.look
        }
    }

    /// Whether the icons are drawn for a dark desktop: the look for every
    /// app is Dark.
    pub fn dark(&self) -> bool {
        self.look_now().mode == Mode::Dark
    }

    fn styled(&self, icon: &RgbaImage, look: &Look) -> Option<RgbaImage> {
        (look.mode != Mode::Original).then(|| icon_looks::restyle(icon, look))
    }
}

/// The look that follows Windows: Dark in dark mode, the apps' own icons
/// in light mode.
pub fn auto_look(look: &Look, windows_dark: bool) -> Look {
    Look {
        mode: if windows_dark {
            Mode::Dark
        } else {
            Mode::Original
        },
        ..*look
    }
}

/// What was last put on the desktop (so a change of Windows' mode can put
/// it there again).
pub fn applied() -> Option<Saved> {
    serde_json::from_slice(&std::fs::read(file("apps-applied.json")?).ok()?).ok()
}

fn remember_applied(saved: &Saved) {
    if let Some(p) = file("apps-applied.json") {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, serde_json::to_vec_pretty(saved).unwrap_or_default());
    }
}

/// While VANTA runs: when Windows goes from light to dark or back and the
/// look on the desktop follows it, the icons are made again for the new
/// mode.
pub fn follow_windows_mode() {
    let _ = std::thread::Builder::new()
        .name("icons-follow-mode".into())
        .spawn(|| {
            // Asleep until Windows says its colours changed.
            let (tx, rx) = std::sync::mpsc::channel();
            crate::hub::on_news(move |n| {
                if matches!(n, crate::hub::News::Setting { name, .. } if name == "ImmersiveColorSet")
                {
                    let _ = tx.send(());
                }
            });
            let mut dark = crate::win32_dark_mode::is_system_dark_mode();
            while rx.recv().is_ok() {
                let now = crate::win32_dark_mode::is_system_dark_mode();
                if now == dark {
                    continue;
                }
                dark = now;
                if let Some(saved) = applied().filter(|s| s.auto) {
                    apply(&saved, &scan(saved.taskbar));
                }
            }
        });
}

fn file(name: &str) -> Option<PathBuf> {
    crate::windows::aesthetics_page::data_dir().map(|d| d.join(name))
}

/// Where the made icons live: `%LOCALAPPDATA%\VANTA\icons`.
fn icons_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("VANTA").join("icons"))
}

fn befores() -> BTreeMap<String, Before> {
    file("apps-originals.json")
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_befores(b: &BTreeMap<String, Before>) {
    if let Some(p) = file("apps-originals.json") {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, serde_json::to_vec_pretty(b).unwrap_or_default());
    }
}

/// A short, stable name for a shortcut's files.
fn stem(key: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.to_lowercase().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// Whether `icon` is one VANTA made.
fn is_ours(icon: &str) -> bool {
    icons_dir().is_some_and(|d| {
        icon.to_lowercase()
            .starts_with(&d.to_string_lossy().to_lowercase())
    })
}

/// The apps: the shortcuts on the desktop (yours, then everyone's) and, with
/// `taskbar`, those pinned to it. Slow (reads every icon): call it off the
/// UI thread.
#[cfg(windows)]
pub fn scan(taskbar: bool) -> Vec<App> {
    let _com = Com::new();
    let mut befores = befores();
    let mut out = Vec::new();
    let mut places = vec![];
    if let Some(d) = known_folder(&windows::Win32::UI::Shell::FOLDERID_Desktop) {
        places.push((d, false, false));
    }
    if let Some(d) = known_folder(&windows::Win32::UI::Shell::FOLDERID_PublicDesktop) {
        places.push((d, true, false));
    }
    if taskbar {
        if let Some(a) = std::env::var_os("APPDATA") {
            places.push((
                PathBuf::from(a)
                    .join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar"),
                false,
                true,
            ));
        }
    }
    let originals = file(crate::data_tidy::ICONS);
    for (dir, locked, on_taskbar) in places {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk") || e.eq_ignore_ascii_case("url"))
            })
            .collect();
        paths.sort();
        for path in paths {
            let key = path.to_string_lossy().into_owned();
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            // Its own icon, kept the first time it is seen (before VANTA
            // changes anything), so later looks start from the real one.
            let kept = originals
                .as_ref()
                .map(|d| d.join(format!("{}.png", stem(&key))));
            let mut icon = kept
                .as_ref()
                .and_then(|p| image::open(p).ok())
                .map(|i| i.to_rgba8());
            let now = icon_location(&path);
            // A Steam game whose icon file Steam has deleted: Windows (and
            // what was kept from it) shows a blank page. Its picture is
            // read from the game itself or from Steam's library instead.
            let own = match &now {
                Some((i, _)) if is_ours(i) => befores.get(&key).map(|b| b.icon.clone()),
                Some((i, _)) => Some(i.clone()),
                None => None,
            };
            if is_url(&path) && own.is_some_and(|i| !i.is_empty() && !Path::new(&i).is_file()) {
                // Nothing of it left on the PC (a game no longer installed):
                // a plain tile rather than the blank page.
                let img = steam_icon(&path).unwrap_or_else(placeholder);
                if let Some(p) = &kept {
                    if let Some(d) = p.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = img.save(p);
                }
                icon = Some(img);
            }
            if icon.is_none() {
                if now.as_ref().is_some_and(|(i, _)| is_ours(i)) {
                    // Changed by VANTA but its own picture is lost: show
                    // what it wears, untouched.
                } else if let Some(img) =
                    url_icon(&path, now.as_ref()).or_else(|| shell_icon(&path))
                {
                    if let Some(p) = &kept {
                        if let Some(d) = p.parent() {
                            let _ = std::fs::create_dir_all(d);
                        }
                        let _ = img.save(p);
                    }
                    icon = Some(img);
                }
            }
            if let Some((i, idx)) = &now {
                if !is_ours(i) && !locked {
                    befores.insert(
                        key.clone(),
                        Before {
                            icon: i.clone(),
                            index: *idx,
                        },
                    );
                }
            }
            let icon = icon.or_else(|| shell_icon(&path));
            if let Some(icon) = icon {
                out.push(App {
                    key,
                    name,
                    locked,
                    on_taskbar,
                    icon,
                });
            }
        }
    }
    save_befores(&befores);
    out
}

#[cfg(not(windows))]
pub fn scan(_taskbar: bool) -> Vec<App> {
    Vec::new()
}

/// Puts each app's look on its shortcut. Returns how many changed.
#[cfg(windows)]
pub fn apply(saved: &Saved, apps: &[App]) -> usize {
    let _com = Com::new();
    let befores = befores();
    let Some(dir) = icons_dir() else {
        return 0;
    };
    let _ = std::fs::create_dir_all(&dir);
    let mut changed = 0;
    for app in apps.iter().filter(|a| !a.locked) {
        if app.on_taskbar && !saved.taskbar {
            continue;
        }
        let path = Path::new(&app.key);
        let now = icon_location(path);
        let s = stem(&app.key);
        match saved.picture_for(app) {
            Some(img) => {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let ico = dir.join(format!("{s}-{stamp}.ico"));
                if std::fs::write(&ico, icon_looks::ico_bytes(&img)).is_err() {
                    continue;
                }
                if set_icon_location(path, &ico.to_string_lossy(), 0) {
                    changed += 1;
                    remove_old(&dir, &s, &ico);
                    notify(path);
                } else {
                    let _ = std::fs::remove_file(&ico);
                }
            }
            None => {
                // Its own icon: back where it pointed before.
                if now.as_ref().is_some_and(|(i, _)| is_ours(i)) {
                    let b = befores.get(&app.key).cloned().unwrap_or(Before {
                        icon: String::new(),
                        index: 0,
                    });
                    if set_icon_location(path, &b.icon, b.index) {
                        changed += 1;
                        remove_old(&dir, &s, Path::new(""));
                        notify(path);
                    }
                }
            }
        }
    }
    notify_all();
    remember_applied(saved);
    changed
}

#[cfg(not(windows))]
pub fn apply(_saved: &Saved, _apps: &[App]) -> usize {
    0
}

/// Where the shortcut at `key` takes its icon from now (development).
#[cfg(windows)]
pub fn where_icon(key: &str) -> Option<(String, i32)> {
    let _com = Com::new();
    icon_location(Path::new(key))
}

#[cfg(not(windows))]
pub fn where_icon(_key: &str) -> Option<(String, i32)> {
    None
}

/// What Windows draws for the shortcut at `key` now (development).
#[cfg(windows)]
pub fn shown(key: &str) -> Option<RgbaImage> {
    let _com = Com::new();
    shell_icon(Path::new(key))
}

#[cfg(not(windows))]
pub fn shown(_key: &str) -> Option<RgbaImage> {
    None
}

/// Every app back to its own icon (the reset, and leaving the feature).
pub fn restore_all() -> usize {
    let saved = Saved {
        look: Look::default(),
        auto: false,
        apps: BTreeMap::new(),
        taskbar: true,
    };
    let apps = scan(true);
    apply(&saved, &apps)
}

/// The icon files made for `stem` before, other than `keep`.
fn remove_old(dir: &Path, stem: &str, keep: &Path) {
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p != keep
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(stem))
            {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

// ── Windows ──────────────────────────────────────────────────────────────

/// COM on this thread for the life of the value.
#[cfg(windows)]
struct Com(bool);

#[cfg(windows)]
impl Com {
    fn new() -> Com {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        // SAFETY: no reserved argument; balanced in Drop on this thread.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

#[cfg(windows)]
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful CoInitializeEx in `new`.
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }
}

#[cfg(windows)]
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn known_folder(id: &windows::core::GUID) -> Option<PathBuf> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{SHGetKnownFolderPath, KNOWN_FOLDER_FLAG};
    // SAFETY: `id` is a live GUID; the returned string is freed below.
    let p = unsafe { SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None) }.ok()?;
    // SAFETY: SHGetKnownFolderPath returned a NUL-terminated string.
    let s = unsafe { p.to_string() }.ok();
    // SAFETY: the string came from SHGetKnownFolderPath, freed once.
    unsafe { CoTaskMemFree(Some(p.0 as *const _)) };
    s.map(PathBuf::from)
}

/// A `.lnk`'s link object, loaded from `path`.
#[cfg(windows)]
fn load_link(
    path: &Path,
    write: bool,
) -> Option<(
    windows::Win32::UI::Shell::IShellLinkW,
    windows::Win32::System::Com::IPersistFile,
)> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ, STGM_READWRITE,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: plain COM creation on a thread with COM set up (`Com`).
    let link: IShellLinkW =
        unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let file: IPersistFile = link.cast().ok()?;
    let w = wide(&path.to_string_lossy());
    // SAFETY: `w` is NUL-terminated and outlives the call.
    unsafe {
        file.Load(
            PCWSTR(w.as_ptr()),
            if write { STGM_READWRITE } else { STGM_READ },
        )
    }
    .ok()?;
    Some((link, file))
}

/// Where a shortcut takes its icon from: the file and the icon's number
/// ("" when it shows its target's own).
#[cfg(windows)]
fn icon_location(path: &Path) -> Option<(String, i32)> {
    if is_url(path) {
        let text = std::fs::read(path).ok()?;
        let text = String::from_utf8_lossy(&text);
        let get = |k: &str| {
            text.lines().find_map(|l| {
                l.trim()
                    .strip_prefix(k)?
                    .strip_prefix('=')
                    .map(str::to_owned)
            })
        };
        let icon = get("IconFile").unwrap_or_default();
        let index = get("IconIndex")
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(0);
        return Some((icon, index));
    }
    let (link, _file) = load_link(path, false)?;
    let mut buf = [0u16; 1024];
    let mut index = 0i32;
    // SAFETY: `buf` and `index` are live out-params of the given sizes.
    unsafe { link.GetIconLocation(&mut buf, &mut index) }.ok()?;
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some((String::from_utf16_lossy(&buf[..n]), index))
}

/// An internet shortcut's own icon file (a game's, from Steam), read
/// directly: Windows shows such shortcuts with a blank page at large sizes.
#[cfg(windows)]
fn url_icon(path: &Path, now: Option<&(String, i32)>) -> Option<RgbaImage> {
    let (icon, _) = now?;
    if !is_url(path) || icon.is_empty() {
        return None;
    }
    let p = Path::new(icon);
    let ext = p.extension()?.to_string_lossy().to_lowercase();
    if !matches!(ext.as_str(), "ico" | "png" | "jpg" | "jpeg" | "bmp") {
        return None;
    }
    icon_looks::load_picture(p).map(|i| fit(&i))
}

/// A Steam game's icon from the PC itself (see `steam_icons`): the game's
/// own program when it has an icon, else the small picture Steam's library
/// keeps. `None` when the shortcut isn't a Steam game's or nothing is found.
#[cfg(windows)]
fn steam_icon(path: &Path) -> Option<RgbaImage> {
    use crate::steam_icons::{self, Source};
    let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    let id = steam_icons::app_id(&text)?;
    let steam = steam_icons::steam_dir()?;
    steam_icons::sources(&steam, id)
        .into_iter()
        .find_map(|source| match source {
            Source::Program(exe) => has_icon(&exe).then(|| shell_icon(&exe)).flatten(),
            Source::Picture(picture) => icon_looks::load_picture(&picture),
        })
}

/// Whether a program carries an icon of its own (without one Windows shows
/// its plain-window picture, which says nothing about the game).
#[cfg(windows)]
fn has_icon(exe: &Path) -> bool {
    let w = wide(&exe.to_string_lossy());
    // SAFETY: `w` is NUL-terminated and outlives the call; with index -1
    // and no buffers the call only counts the icons.
    unsafe {
        windows::Win32::UI::Shell::ExtractIconExW(
            windows::core::PCWSTR(w.as_ptr()),
            -1,
            None,
            None,
            0,
        ) > 0
    }
}

fn is_url(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("url"))
}

/// Points the shortcut at `icon` (number `index`); "" = its target's own.
#[cfg(windows)]
fn set_icon_location(path: &Path, icon: &str, index: i32) -> bool {
    use windows::core::PCWSTR;
    if is_url(path) {
        let Ok(bytes) = std::fs::read(path) else {
            return false;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut lines: Vec<String> = text
            .lines()
            .filter(|l| {
                let t = l.trim_start();
                !t.starts_with("IconFile=") && !t.starts_with("IconIndex=")
            })
            .map(str::to_owned)
            .collect();
        if !icon.is_empty() {
            let at = lines
                .iter()
                .position(|l| l.trim().eq_ignore_ascii_case("[InternetShortcut]"))
                .map_or(lines.len(), |i| i + 1);
            lines.insert(at, format!("IconIndex={index}"));
            lines.insert(at, format!("IconFile={icon}"));
        }
        return std::fs::write(path, lines.join("\r\n") + "\r\n").is_ok();
    }
    let Some((link, file)) = load_link(path, true) else {
        return false;
    };
    let w = wide(icon);
    let p = wide(&path.to_string_lossy());
    // SAFETY: `w` and `p` are NUL-terminated and outlive the calls.
    unsafe {
        link.SetIconLocation(PCWSTR(w.as_ptr()), index).is_ok()
            && file.Save(PCWSTR(p.as_ptr()), true).is_ok()
    }
}

/// The icon Windows shows for `path`, at 256 pixels, trimmed and centred
/// (a small icon made bigger, so it doesn't sit tiny in the middle).
#[cfg(windows)]
fn shell_icon(path: &Path) -> Option<RgbaImage> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, ReleaseDC, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
        DIB_RGB_COLORS,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY,
    };
    let w = wide(&path.to_string_lossy());
    // SAFETY: `w` is NUL-terminated and outlives the call.
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(w.as_ptr()), None) }.ok()?;
    // SAFETY: a live factory; the bitmap it returns is deleted below.
    let bmp = unsafe {
        factory.GetImage(
            SIZE { cx: 256, cy: 256 },
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
        )
    }
    .ok()?;
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: 256,
            biHeight: -256,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut px = vec![0u8; 256 * 256 * 4];
    // SAFETY: the screen's DC, released right below.
    let hdc = unsafe { GetDC(None) };
    // SAFETY: `px` holds exactly what `bmi` describes; `bmp` is live.
    let lines = unsafe {
        GetDIBits(
            hdc,
            bmp,
            0,
            256,
            Some(px.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    // SAFETY: from GetDC above, released once; `bmp` is ours to delete.
    unsafe {
        ReleaseDC(None, hdc);
        let _ = DeleteObject(bmp.into());
    }
    if lines == 0 {
        return None;
    }
    let has_alpha = px.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
    // The shell hands over premultiplied colour; undo it.
    let premultiplied = has_alpha
        && px
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
    let mut img = RgbaImage::new(256, 256);
    for (i, p) in px.as_chunks::<4>().0.iter().enumerate() {
        let a = if has_alpha { p[3] } else { 255 };
        let un = |c: u8| {
            if premultiplied && a > 0 {
                ((u32::from(c) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
            } else {
                c
            }
        };
        img.put_pixel(
            (i % 256) as u32,
            (i / 256) as u32,
            image::Rgba([un(p[2]), un(p[1]), un(p[0]), a]),
        );
    }
    clear_backdrop(&mut img);
    Some(fit(&img))
}

/// An old, small icon the shell drew on a dark square at the large size
/// (sometimes with a lighter frame): the square's layers, taken from the
/// edges inwards while they are dark and plain, become clear — only when
/// what is left is small, so a real full-square icon keeps its background.
fn clear_backdrop(img: &mut RgbaImage) {
    let (w, h) = img.dimensions();
    let dark = |p: &image::Rgba<u8>| {
        p[3] >= 250 && u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]) < 3 * 90
    };
    let mut seen = vec![false; (w * h) as usize];
    for pass in 0..4u32 {
        // The next layer's colour: the first pixel not taken yet on the
        // diagonal from the top-left corner.
        let Some(k) = (0..w.min(h) / 2).find(|&k| !seen[(k * w + k) as usize]) else {
            return;
        };
        let c = *img.get_pixel(k, k);
        if !dark(&c) {
            return;
        }
        let same = |p: &image::Rgba<u8>| p[3] >= 250 && (0..3).all(|i| p[i].abs_diff(c[i]) <= 10);
        let mut stack = vec![(k, k)];
        if pass == 0 {
            for x in 0..w {
                stack.push((x, 0));
                stack.push((x, h - 1));
            }
            for y in 0..h {
                stack.push((0, y));
                stack.push((w - 1, y));
            }
        }
        while let Some((x, y)) = stack.pop() {
            let i = (y * w + x) as usize;
            if seen[i] || !same(img.get_pixel(x, y)) {
                continue;
            }
            seen[i] = true;
            if x > 0 {
                stack.push((x - 1, y));
            }
            if x + 1 < w {
                stack.push((x + 1, y));
            }
            if y > 0 {
                stack.push((x, y - 1));
            }
            if y + 1 < h {
                stack.push((x, y + 1));
            }
        }
        // What is left: is it small?
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for y in 0..h {
            for x in 0..w {
                if !seen[(y * w + x) as usize] && img.get_pixel(x, y)[3] > 8 {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        if x1 >= x0 && (x1 - x0).max(y1 - y0) < w / 2 {
            for (i, p) in img.pixels_mut().enumerate() {
                if seen[i] {
                    p[3] = 0;
                }
            }
            return;
        }
    }
}

/// The icon of a shortcut whose own picture is nowhere on the PC: a quiet
/// dark tile with a "play" mark, the size and shape of the others.
fn placeholder() -> RgbaImage {
    const N: u32 = 256;
    const SS: u32 = 3; // samples per pixel, each way
    let inside_tile = |x: f32, y: f32| {
        // A rounded square, 16 px in from the edges.
        let (lo, hi, r) = (16.0, 240.0, 52.0);
        if x < lo || x > hi || y < lo || y > hi {
            return false;
        }
        let cx = x.clamp(lo + r, hi - r);
        let cy = y.clamp(lo + r, hi - r);
        (x - cx).hypot(y - cy) <= r
    };
    let inside_mark = |x: f32, y: f32| {
        // A triangle pointing right, optically centred.
        let (left, right, half) = (104.0, 168.0, 38.0);
        x >= left && x <= right && (y - 128.0).abs() <= half * (right - x) / (right - left)
    };
    let mut out = RgbaImage::new(N, N);
    for py in 0..N {
        for px in 0..N {
            let (mut tile, mut mark) = (0u32, 0u32);
            for sy in 0..SS {
                for sx in 0..SS {
                    let x = px as f32 + (sx as f32 + 0.5) / SS as f32;
                    let y = py as f32 + (sy as f32 + 0.5) / SS as f32;
                    if inside_tile(x, y) {
                        tile += 1;
                        if inside_mark(x, y) {
                            mark += 1;
                        }
                    }
                }
            }
            if tile == 0 {
                continue;
            }
            let all = (SS * SS) as f32;
            // The tile a little lighter at the top; the mark a soft grey.
            let shade = 46.0 - 10.0 * py as f32 / N as f32;
            let m = mark as f32 / tile as f32;
            let c = |base: f32, over: f32| (base * (1.0 - m) + over * m).round() as u8;
            out.put_pixel(
                px,
                py,
                image::Rgba([
                    c(shade, 150.0),
                    c(shade, 150.0),
                    c(shade + 6.0, 160.0),
                    (255.0 * tile as f32 / all).round() as u8,
                ]),
            );
        }
    }
    out
}

/// The drawn part of `img`, centred on 256 pixels and made at least 200
/// big.
fn fit(img: &RgbaImage) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] > 8 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    if x1 < x0 || y1 < y0 {
        return img.clone();
    }
    let side = (x1 - x0 + 1).max(y1 - y0 + 1);
    if side >= 200 {
        return img.clone();
    }
    let part = image::imageops::crop_imm(img, x0, y0, x1 - x0 + 1, y1 - y0 + 1).to_image();
    let k = 224.0 / side as f32;
    let (nw, nh) = (
        ((part.width() as f32 * k).round() as u32).max(1),
        ((part.height() as f32 * k).round() as u32).max(1),
    );
    let big = image::imageops::resize(&part, nw, nh, image::imageops::FilterType::CatmullRom);
    let mut out = RgbaImage::new(256, 256);
    image::imageops::overlay(
        &mut out,
        &big,
        i64::from((256 - nw) / 2),
        i64::from((256 - nh) / 2),
    );
    out
}

#[cfg(windows)]
fn notify(path: &Path) {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_UPDATEITEM, SHCNF_PATHW};
    let w = wide(&path.to_string_lossy());
    // SAFETY: `w` is NUL-terminated and outlives the call.
    unsafe {
        crate::counters::count("windows: shell change notice");
        SHChangeNotify(SHCNE_UPDATEITEM, SHCNF_PATHW, Some(w.as_ptr().cast()), None);
    }
}

/// Tells Explorer to draw every icon again.
#[cfg(windows)]
fn notify_all() {
    use windows::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
    // SAFETY: no items with this event.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_placeholder_is_a_tile_with_clear_corners() {
        let p = placeholder();
        assert_eq!(p.dimensions(), (256, 256));
        assert_eq!(p.get_pixel(2, 2)[3], 0, "corners are clear");
        assert_eq!(p.get_pixel(128, 40)[3], 255, "the tile is solid");
        // The mark is lighter than the tile around it.
        assert!(p.get_pixel(128, 128)[0] > p.get_pixel(60, 128)[0] + 60);
    }

    #[test]
    fn a_small_icon_is_made_bigger() {
        let mut img = RgbaImage::new(256, 256);
        for y in 104..152 {
            for x in 104..152 {
                img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
            }
        }
        let out = fit(&img);
        assert_eq!(out.get_pixel(10, 128)[3], 0);
        assert_eq!(out.get_pixel(24, 128)[3], 255);
    }

    #[test]
    fn a_small_icon_on_a_black_square_loses_the_square() {
        let mut img = RgbaImage::from_pixel(256, 256, image::Rgba([0, 0, 0, 255]));
        for y in 112..144 {
            for x in 112..144 {
                img.put_pixel(x, y, image::Rgba([0, 200, 0, 255]));
            }
        }
        let mut full = img.clone();
        clear_backdrop(&mut img);
        assert_eq!(img.get_pixel(5, 5)[3], 0);
        assert_eq!(img.get_pixel(120, 120)[3], 255);
        // A frame of another dark colour around the square goes too.
        let mut framed = RgbaImage::from_pixel(256, 256, image::Rgba([60, 60, 60, 255]));
        for y in 2..254 {
            for x in 2..254 {
                framed.put_pixel(x, y, image::Rgba([20, 20, 20, 255]));
            }
        }
        for y in 112..144 {
            for x in 112..144 {
                framed.put_pixel(x, y, image::Rgba([0, 200, 0, 255]));
            }
        }
        clear_backdrop(&mut framed);
        assert_eq!(framed.get_pixel(0, 0)[3], 0);
        assert_eq!(framed.get_pixel(50, 50)[3], 0);
        assert_eq!(framed.get_pixel(120, 120)[3], 255);
        // A big drawing keeps its black square.
        for y in 20..236 {
            full.put_pixel(128, y, image::Rgba([255, 255, 255, 255]));
        }
        for x in 20..236 {
            full.put_pixel(x, 128, image::Rgba([255, 255, 255, 255]));
        }
        clear_backdrop(&mut full);
        assert_eq!(full.get_pixel(5, 5)[3], 255);
    }

    #[test]
    fn the_look_that_follows_windows_is_dark_at_night_and_the_apps_own_by_day() {
        let chosen = Look {
            mode: Mode::Tinted,
            hue: 0.2,
            strength: 0.5,
        };
        assert_eq!(auto_look(&chosen, true).mode, Mode::Dark);
        assert_eq!(auto_look(&chosen, false).mode, Mode::Original);
        assert_eq!(auto_look(&chosen, true).hue, 0.2);
    }

    #[test]
    fn choices_saved_before_the_new_ones_still_read() {
        let old = r#"{"look":{"mode":"Dark","hue":0.5,"strength":0.8},"apps":{"a.lnk":"Follow"},"taskbar":true}"#;
        let saved: Saved = serde_json::from_str(old).unwrap();
        assert!(!saved.auto && saved.taskbar);
        assert_eq!(saved.look.mode, Mode::Dark);
    }

    #[test]
    fn stems_are_stable() {
        assert_eq!(stem("C:\\A\\b.lnk"), stem("c:\\a\\B.LNK"));
    }
}
