//! Themes on VANTA's surfaces (`04` S6, `vanta_core::theme`): a picture
//! or a looping video behind the island, the notch, the overlay's and the
//! clock's plates and, when asked, the bar, with a scrim over it that keeps
//! what is drawn on it legible.
//!
//! VANTA's own themes are installed beside it (`themes\`, made by `cargo
//! xtask themes`); the user's are in `<data>\themes\`. One theme is chosen
//! for all the surfaces (`Settings::themes`). Each surface's plate takes a
//! [`Backing`]: the theme's still (the loop's first frame) under its scrim,
//! in place of the glass. The video plays only on the open island
//! (`_dev/decisions.md`): its player is made when the panel opens and let
//! go when it closes, so a video theme costs nothing while the island
//! rests (`08` §1). Another theme cross-fades every backing in 240 ms.

#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use vanta_core::bar_look::Rgb;
use vanta_core::theme::{self as core, Kind, Look, Pack, Theme, Themes};
use vanta_ui::effects::{self, Mode};
use vanta_ui::glass::{Glass, Plate, State};
use vanta_ui::surface::{d2d, Surface};
use vanta_ui::tokens::motion::REDUCED_FADE;
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::Ui;
use windows::core::{Interface, Ref, Result, HSTRING};
use windows::Foundation::{Size, TypedEventHandler};
use windows::Media::Core::MediaSource;
use windows::Media::Playback::MediaPlaybackSession;
use windows::Media::Playback::{MediaPlaybackState, MediaPlayer, MediaPlayerSurface};
use windows::Storage::FileAccessMode;
use windows::Storage::Streams::{FileRandomAccessStream, IRandomAccessStream};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE;
use windows::UI::Color;
use windows::UI::Composition::{
    CompositionBrush, CompositionColorBrush, CompositionObject, CompositionStretch,
    CompositionSurfaceBrush, ContainerVisual, ICompositionSurface, SpriteVisual,
};
use windows_numerics::Vector2;

use super::theme_media::Made;

/// The most a manifest may take, and a theme's media.
const MANIFEST_MAX: u64 = 4 << 20;
pub const MEDIA_MAX: u64 = 512 << 20;
/// A still is decoded to at most this many pixels along its longer side
/// (the open island at 200 % and Large is 722 pixels wide), and to more
/// when it is zoomed in on, up to the second.
const STILL_MAX: u32 = 1600;
const STILL_ZOOMED: u32 = 2560;
/// The same for a page's preview, and for a theme's card.
const STILL_PREVIEW: u32 = 960;
pub const STILL_CARD: u32 = 480;
/// The halftone screen's cell, DIPs.
const HALFTONE_CELL: f32 = 6.0;
/// The video comes in over the still this long, seconds.
const VIDEO_IN: f32 = 0.120;

/// A theme and the file it is in.
#[derive(Clone, Debug)]
pub struct Found {
    pub file: PathBuf,
    pub theme: Theme,
    /// VANTA's own, not the user's.
    pub own: bool,
}

/// Where VANTA's own themes are: `themes\` beside the program; a
/// development build also reads the project's `assets\themes\`.
pub fn own_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|p| p.join("themes")))
        .into_iter()
        .collect();
    if cfg!(debug_assertions) {
        dirs.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/themes"));
    }
    dirs
}

/// Where the user's themes are: `<data>\themes\`.
pub fn user_dir() -> Option<PathBuf> {
    vanta_core::paths::data_dir().map(|d| d.join("themes"))
}

/// Every theme VANTA knows, its own first; an id met twice is the first's.
pub fn all() -> Vec<Found> {
    let dirs = own_dirs()
        .into_iter()
        .map(|d| (d, true))
        .chain(user_dir().map(|d| (d, false)));
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for (dir, own) in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(core::EXTENSION))
            })
            .collect();
        files.sort();
        for file in files {
            let pack = match read_pack(&file) {
                Ok(pack) => pack,
                Err(e) => {
                    crate::log::error("theme", &format!("{}: {e}", file.display()));
                    continue;
                }
            };
            for theme in pack.themes {
                if seen.insert(theme.id.clone()) {
                    found.push(Found {
                        file: file.clone(),
                        theme,
                        own,
                    });
                }
            }
        }
    }
    found
}

/// The theme `id`, wherever it is.
pub fn find(id: &str) -> Option<Found> {
    all().into_iter().find(|f| f.theme.id == id)
}

/// Reads a theme file's manifest; every file it names is in it.
pub fn read_pack(file: &Path) -> std::result::Result<Pack, String> {
    let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let json = entry(&mut zip, core::MANIFEST, MANIFEST_MAX).ok_or("no theme.json")?;
    let pack = Pack::read(std::str::from_utf8(&json).map_err(|e| e.to_string())?)?;
    for t in &pack.themes {
        for name in [&t.media.file, &t.still] {
            if zip.index_for_name(name).is_none() {
                return Err(format!("{}: {name} is not in the file", t.id));
            }
        }
    }
    Ok(pack)
}

/// One entry of a zip, whole; none when it is not there or too big.
fn entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str, max: u64) -> Option<Vec<u8>> {
    let file = zip.by_name(name).ok()?;
    if file.size() > max {
        return None;
    }
    let mut bytes = Vec::new();
    // The size in a zip's index can lie: the read is capped too.
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

fn file_of(found: &Found, name: &str, max: u64) -> std::result::Result<Vec<u8>, String> {
    let f = std::fs::File::open(&found.file).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    entry(&mut zip, name, max).ok_or_else(|| format!("{name}: missing or too large"))
}

/// Why a theme file was not added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refused {
    /// VANTA has its theme of this id.
    Known(String),
    /// It could not be read, or the copy not written.
    Unread(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Refused::Known(id) => write!(f, "{id} is there already"),
            Refused::Unread(e) => f.write_str(e),
        }
    }
}

/// Adds the themes in `file` to the user's (a copy in `<data>\themes\`);
/// the ids it brought. A file with a theme VANTA knows already is refused.
pub fn import(file: &Path) -> std::result::Result<Vec<String>, Refused> {
    let unread = |e: &dyn std::fmt::Display| Refused::Unread(e.to_string());
    let pack = read_pack(file).map_err(|e| unread(&e))?;
    let known: HashSet<String> = all().into_iter().map(|f| f.theme.id).collect();
    if let Some(t) = pack.themes.iter().find(|t| known.contains(&t.id)) {
        return Err(Refused::Known(t.id.clone()));
    }
    let id = &pack.themes[0].id;
    let mut to = user_file(id).map_err(|e| unread(&e))?;
    // One of that name may still have the other themes it came with.
    let mut number = 1;
    while to.exists() {
        number += 1;
        to = user_file(&format!("{id}-{number}")).map_err(|e| unread(&e))?;
    }
    // Whole or not at all, as a theme written here is.
    let part = to.with_extension("part");
    if let Err(e) = std::fs::copy(file, &part).and_then(|_| std::fs::rename(&part, &to)) {
        let _ = std::fs::remove_file(&part);
        return Err(unread(&e));
    }
    let ids: Vec<String> = pack.themes.into_iter().map(|t| t.id).collect();
    ids.iter().for_each(|id| take_out(id));
    Ok(ids)
}

/// Where the user's theme `id` is kept; its folder is there.
fn user_file(id: &str) -> std::result::Result<PathBuf, String> {
    let dir = user_dir().ok_or("no data folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.join(format!("{id}.{}", core::EXTENSION)))
}

/// A theme file being written.
type Out = zip::ZipWriter<std::fs::File>;

/// Writes the theme file `to` with `fill`, whole or not at all: beside it
/// first, then in its place.
fn written(
    to: &Path,
    fill: impl FnOnce(&mut Out) -> std::result::Result<(), String>,
) -> std::result::Result<(), String> {
    let part = to.with_extension(format!("{}.part", core::EXTENSION));
    let write = || {
        let f = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut z = zip::ZipWriter::new(f);
        fill(&mut z)?;
        z.finish().map_err(|e| e.to_string())?;
        std::fs::rename(&part, to).map_err(|e| e.to_string())
    };
    let done = write();
    if done.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    done
}

/// `pack`'s manifest into `z`.
fn put_manifest(z: &mut Out, pack: &Pack) -> std::result::Result<(), String> {
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    z.start_file(core::MANIFEST, deflated)
        .map_err(|e| e.to_string())?;
    z.write_all(pack.write().as_bytes())
        .map_err(|e| e.to_string())
}

/// What `from` holds into `z` as `name`, as it is (pictures and videos are
/// compressed already).
fn put_file(z: &mut Out, name: &str, from: &mut dyn Read) -> std::result::Result<(), String> {
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.start_file(name, stored).map_err(|e| e.to_string())?;
    std::io::copy(from, z).map_err(|e| e.to_string())?;
    Ok(())
}

/// Saves a theme made from the user's own picture or video.
pub fn add(made: &Made) -> std::result::Result<(), String> {
    let t = &made.theme;
    t.check()?;
    written(&user_file(&t.id)?, |z| {
        let pack = Pack {
            format: core::FORMAT,
            themes: vec![t.clone()],
        };
        put_manifest(z, &pack)?;
        if let Some(video) = &made.video {
            let mut video = std::fs::File::open(video).map_err(|e| e.to_string())?;
            put_file(z, &t.media.file, &mut video)?;
        }
        put_file(z, &t.still, &mut made.still.as_slice())
    })?;
    take_out(&t.id);
    Ok(())
}

/// Takes the video of theme `id` out of its file, before it is put on:
/// it can be large, and the thread that puts themes on draws too.
fn take_out(id: &str) {
    let Some(found) = find(id).filter(|f| f.theme.media.kind == Kind::Video) else {
        return;
    };
    if let Err(e) = media_file(&found) {
        crate::log::error("theme", &format!("{id}: {e}"));
    }
}

/// Puts the files `pack` names in `z` as they are in `old`.
fn put_again(
    z: &mut Out,
    pack: &Pack,
    old: &mut zip::ZipArchive<std::fs::File>,
) -> std::result::Result<(), String> {
    let mut copied = HashSet::new();
    for name in pack.themes.iter().flat_map(|t| [&t.media.file, &t.still]) {
        if copied.insert(name.as_str()) {
            let entry = old.by_name(name).map_err(|e| e.to_string())?;
            z.raw_copy_file(entry).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Writes the user's theme file `file` again, its themes as `change`
/// leaves them, with the files they name.
fn rewrite(file: &Path, change: impl FnOnce(&mut Pack)) -> std::result::Result<(), String> {
    let mut pack = read_pack(file)?;
    change(&mut pack);
    for t in &pack.themes {
        t.check()?;
    }
    written(file, move |z| {
        let f = std::fs::File::open(file).map_err(|e| e.to_string())?;
        let mut old = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        put_manifest(z, &pack)?;
        put_again(z, &pack, &mut old)
    })
}

/// Shows another part of the user's theme `id` and calls it `name`.
pub fn reframe(
    id: &str,
    focus: [f32; 2],
    zoom: f32,
    name: &str,
) -> std::result::Result<(), String> {
    let found = users(id)?;
    rewrite(&found.file, |pack| {
        for t in pack.themes.iter_mut().filter(|t| t.id == id) {
            t.focus = focus;
            t.zoom = zoom;
            // A name given stands in both languages.
            if name_of(t) != name {
                t.name = [("en".to_owned(), name.to_owned())].into();
            }
        }
    })
}

/// `theme`'s name in the language in use.
pub fn name_of(theme: &Theme) -> &str {
    theme.name_in(if crate::i18n::is_arabic() { "ar" } else { "en" })
}

/// The theme `id`, when it is the user's.
fn users(id: &str) -> std::result::Result<Found, String> {
    find(id)
        .filter(|f| !f.own)
        .ok_or_else(|| format!("{id} is not one of the user's"))
}

/// A theme taken away, kept until this goes, to put it back.
#[derive(Debug)]
pub struct Removed {
    id: String,
    file: PathBuf,
    kept: PathBuf,
}

impl Removed {
    /// Puts the theme back.
    pub fn put_back(&self) -> std::result::Result<(), String> {
        std::fs::rename(&self.kept, &self.file).map_err(|e| e.to_string())?;
        take_out(&self.id);
        Ok(())
    }
}

impl Drop for Removed {
    fn drop(&mut self) {
        let held = |file: &Path| {
            std::fs::remove_file(file).is_err_and(|e| e.kind() != std::io::ErrorKind::NotFound)
        };
        if !held(&self.kept) {
            return;
        }
        // Another program (a virus scanner, a backup) has it open: it is
        // tried again for a while, beside the window.
        let kept = self.kept.clone();
        let again = move || {
            for _ in 0..100 {
                std::thread::sleep(std::time::Duration::from_millis(100));
                if !held(&kept) {
                    return;
                }
            }
        };
        let thread = std::thread::Builder::new().name("vanta-theme-removed".into());
        if let Err(e) = thread.spawn(again) {
            crate::log::error("themes", &e);
        }
    }
}

/// Deletes what a VANTA before this one left in `dir`: it ended while a
/// theme could still be put back.
fn clear(dir: &Path) {
    let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
    for file in files.map(|f| f.path()) {
        if file.extension().is_some_and(|e| e == core::EXTENSION) {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// Takes the user's theme `id` away. Of a file with several themes, only
/// it goes.
pub fn remove(id: &str) -> std::result::Result<Removed, String> {
    /// Each copy has a name of its own: two themes of one file may be
    /// taken away one after the other.
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let found = users(id)?;
    let dir = user_dir().ok_or("no data folder")?.join("removed");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if number == 0 {
        clear(&dir);
    }
    let removed = Removed {
        id: id.to_owned(),
        kept: dir.join(format!("{id}-{number}.{}", core::EXTENSION)),
        file: found.file.clone(),
    };
    if read_pack(&found.file)?.themes.len() == 1 {
        std::fs::rename(&found.file, &removed.kept).map_err(|e| e.to_string())?;
    } else {
        std::fs::copy(&found.file, &removed.kept).map_err(|e| e.to_string())?;
        rewrite(&found.file, |pack| pack.themes.retain(|t| t.id != id))?;
    }
    // Its video as the player had it.
    if let Some(local) = vanta_core::paths::local_dir() {
        let taken = local.join("themes").join(id).join(&found.theme.media.file);
        let _ = std::fs::remove_file(taken);
        let _ = std::fs::remove_dir(local.join("themes").join(id));
    }
    Ok(removed)
}

/// Writes theme `id` alone, with its files, to `to`.
pub fn export(id: &str, to: &Path) -> std::result::Result<(), String> {
    let found = find(id).ok_or_else(|| format!("no theme {id}"))?;
    let pack = Pack {
        format: core::FORMAT,
        themes: vec![found.theme],
    };
    written(to, move |z| {
        let f = std::fs::File::open(&found.file).map_err(|e| e.to_string())?;
        let mut old = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
        put_manifest(z, &pack)?;
        put_again(z, &pack, &mut old)
    })
}

/// The file at `path` as a stream the player reads from its own threads.
/// Not a `file:` address: one whose folder has a `#`, a space or Arabic
/// letters in its name played nothing (`tests/themes.rs`, whose data
/// folder is named so). Opened on Windows' threads: a local file, done at
/// once.
pub(super) fn file_stream(path: &Path) -> Result<IRandomAccessStream> {
    FileRandomAccessStream::OpenAsync(&HSTRING::from(path.as_os_str()), FileAccessMode::Read)?
        .join()
}

/// The theme's media as a file the player opens: taken out of the theme's
/// zip into `<local>\themes\<id>\` the first time.
fn media_file(found: &Found) -> std::result::Result<PathBuf, String> {
    let t = &found.theme;
    let dir = vanta_core::paths::local_dir()
        .ok_or("no local folder")?
        .join("themes")
        .join(&t.id);
    let to = dir.join(&t.media.file);
    // Taken out once: the zip's index gives its size without reading it.
    let f = std::fs::File::open(&found.file).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
    let entry = zip.by_name(&t.media.file).map_err(|e| e.to_string())?;
    let size = entry.size();
    if std::fs::metadata(&to).is_ok_and(|m| m.len() == size) {
        return Ok(to);
    }
    let too_large = || format!("{}: too large", t.media.file);
    if size > MEDIA_MAX {
        return Err(too_large());
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let part = dir.join(format!("{}.part", t.media.file));
    let copied = std::fs::File::create(&part)
        // The size in a zip's index can lie: the read is capped too.
        .and_then(|mut out| std::io::copy(&mut entry.take(MEDIA_MAX + 1), &mut out))
        .map_err(|e| e.to_string())
        .and_then(|n| {
            if n > MEDIA_MAX {
                Err(too_large())
            } else {
                Ok(())
            }
        });
    if let Err(e) = copied {
        // A disk that filled up is not left full.
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    std::fs::rename(&part, &to).map_err(|e| e.to_string())?;
    Ok(to)
}

/// The theme's still, decoded: at most `side` along its longer side, more
/// when it is zoomed in on.
pub fn still_pixels(found: &Found, side: u32) -> std::result::Result<Pixels, String> {
    let bytes = file_of(found, &found.theme.still, MEDIA_MAX)?;
    let picture = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let side = ((side as f32 * found.theme.zoom) as u32).min(STILL_ZOOMED);
    let picture = if picture.width().max(picture.height()) > side {
        // The mean of the pixels each one covers: as smooth here as a
        // filter, in half its time (a theme is put on while it is drawn).
        picture.thumbnail(side, side)
    } else {
        picture
    };
    let rgba = picture.into_rgba8();
    let (width, height) = rgba.dimensions();
    // Premultiplied blue-green-red-alpha.
    let mut bgra = rgba.into_raw();
    for p in bgra.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        let a = u16::from(p[3]);
        if a < 255 {
            for v in &mut p[..3] {
                *v = ((u16::from(*v) * a + 127) / 255) as u8;
            }
        }
    }
    Ok(Pixels {
        width,
        height,
        bgra,
    })
}

fn fail(what: impl std::fmt::Display) -> windows::core::Error {
    windows::core::Error::new(E_FAIL, what.to_string())
}

/// Which surface a backing lies under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The open island.
    Island,
    /// The overlay's plate: the island at rest, the notch, the overlay.
    Plate,
    Clock,
    /// Only when "also on the bar" is on.
    Bar,
    /// The widgets panel's head (`04` S6).
    Panel,
}

/// The theme on screen and what was made for it.
struct Shown {
    found: Found,
    still: Surface,
}

thread_local! {
    /// Stills made for backings that show one theme whatever is chosen
    /// ([`Backing::pinned`]), by theme and size: made once while one shows
    /// it.
    static PINNED: RefCell<HashMap<(String, u32), Weak<Shown>>> = RefCell::default();
}

/// A theme's still made for backings that show that theme whatever is
/// chosen (its card, its editor). Cloning gives another handle.
#[derive(Clone)]
pub struct Still(Rc<Shown>);

impl Still {
    /// `found`'s, of the `pixels` it was decoded to at `side`
    /// ([`still_pixels`]); kept while something shows it ([`Still::kept`]).
    pub fn new(ui: &Rc<Ui>, found: Found, pixels: Pixels, side: u32) -> Result<Still> {
        let id = found.theme.id.clone();
        let shown = Rc::new(Shown {
            found,
            still: surface_of(ui, pixels)?,
        });
        keep_pinned(&id, side, &shown);
        Ok(Still(shown))
    }

    /// The one of theme `id` at `side`, if something shows it.
    pub fn kept(id: &str, side: u32) -> Option<Still> {
        pinned_kept(id, side).map(Still)
    }

    /// `theme`'s, not saved yet, of its still's `pixels`.
    pub fn draft(ui: &Rc<Ui>, theme: Theme, pixels: Pixels) -> Result<Still> {
        Ok(Still(Rc::new(Shown {
            found: Found {
                file: PathBuf::new(),
                theme,
                own: false,
            },
            still: surface_of(ui, pixels)?,
        })))
    }

    /// The same picture, another part of it.
    #[must_use]
    pub fn framed(&self, focus: [f32; 2], zoom: f32) -> Still {
        let mut found = self.0.found.clone();
        found.theme.focus = focus;
        found.theme.zoom = zoom;
        Still(Rc::new(Shown {
            found,
            still: self.0.still.clone(),
        }))
    }

    pub fn theme(&self) -> &Theme {
        &self.0.found.theme
    }
}

fn pinned_kept(id: &str, side: u32) -> Option<Rc<Shown>> {
    PINNED.with(|p| {
        p.borrow()
            .get(&(id.to_owned(), side))
            .and_then(Weak::upgrade)
    })
}

fn keep_pinned(id: &str, side: u32, shown: &Rc<Shown>) {
    PINNED.with(|p| {
        let mut p = p.borrow_mut();
        p.retain(|_, w| w.strong_count() > 0);
        p.insert((id.to_owned(), side), Rc::downgrade(shown));
    });
}

/// `pixels` as the compositor keeps them.
fn surface_of(ui: &Rc<Ui>, pixels: Pixels) -> Result<Surface> {
    let size = Size {
        Width: pixels.width as f32,
        Height: pixels.height as f32,
    };
    let pixels = Rc::new(pixels);
    ui.surfaces().create(
        size,
        1.0,
        Box::new(move |dc, size| draw_pixels(dc, &pixels, (0.0, 0.0, size.Width, size.Height))),
    )
}

/// `found`'s still at `side`, made for `ui`; none when it cannot be read
/// (the log says why).
fn shown_of(ui: &Rc<Ui>, found: Found, side: u32) -> Result<Option<Rc<Shown>>> {
    match still_pixels(&found, side) {
        Ok(pixels) => {
            let still = surface_of(ui, pixels)?;
            Ok(Some(Rc::new(Shown { found, still })))
        }
        Err(e) => {
            crate::log::error("theme", &format!("{}: {e}", found.theme.id));
            Ok(None)
        }
    }
}

/// The still of the theme `id`, shared by the backings pinned to it.
fn pinned_shown(ui: &Rc<Ui>, id: &str) -> Result<Option<Rc<Shown>>> {
    if let Some(shown) = pinned_kept(id, STILL_PREVIEW) {
        return Ok(Some(shown));
    }
    let Some(found) = find(id) else {
        crate::log::error("theme", &format!("{id}: no such theme"));
        return Ok(None);
    };
    let shown = shown_of(ui, found, STILL_PREVIEW)?;
    if let Some(s) = &shown {
        keep_pinned(id, STILL_PREVIEW, s);
    }
    Ok(shown)
}

/// The themes on one UI thread: the one chosen, and the backings that
/// show it. It lasts while a backing does.
pub struct Engine {
    ui: Weak<Ui>,
    chosen: RefCell<Themes>,
    shown: RefCell<Option<Rc<Shown>>>,
    backings: RefCell<Vec<Weak<Backing>>>,
    /// Windows' high contrast is on: no theme shows, the surfaces take
    /// the system's colours (`02` §11).
    contrast: Cell<bool>,
}

thread_local! {
    static ENGINE: RefCell<Weak<Engine>> = const { RefCell::new(Weak::new()) };
    /// Videos started and not yet showing, by number.
    static NEXT_VIDEO: Cell<u64> = const { Cell::new(0) };
    /// How long the last cross-fade took, start to end (tests).
    static LAST_FADE: Cell<Option<Duration>> = const { Cell::new(None) };
    /// The glass watched for high contrast, its UI's motion for reduced
    /// motion (a UI made again has another).
    static WATCHED: RefCell<Weak<Glass>> = const { RefCell::new(Weak::new()) };
}

/// This thread's engine, if one lives. None once the thread's locals are
/// going: an animation ending as a surface's state is dropped then still
/// calls the motion watcher.
fn engine() -> Option<Rc<Engine>> {
    ENGINE.try_with(|e| e.borrow().upgrade()).ok().flatten()
}

impl Engine {
    fn get(ui: &Rc<Ui>, themes: &Themes) -> Result<Rc<Engine>> {
        let now = engine();
        if let Some(engine) = now.filter(|e| e.ui.upgrade().is_some_and(|u| Rc::ptr_eq(&u, ui))) {
            return Ok(engine);
        }
        let glass = ui.glass()?;
        let engine = Rc::new(Engine {
            ui: Rc::downgrade(ui),
            chosen: RefCell::new(themes.clone()),
            shown: RefCell::default(),
            backings: RefCell::default(),
            contrast: Cell::new(glass.state() == State::HighContrast),
        });
        let watched =
            WATCHED.with(|w| w.borrow().upgrade().is_some_and(|g| Rc::ptr_eq(&g, &glass)));
        if !watched {
            WATCHED.with(|w| *w.borrow_mut() = Rc::downgrade(&glass));
            glass.watch(contrast_changed);
            ui.motion().watch(motion_changed);
        }
        engine.load(ui)?;
        ENGINE.with(|e| *e.borrow_mut() = Rc::downgrade(&engine));
        Ok(engine)
    }

    /// Makes the chosen theme's still; none when no theme is chosen or it
    /// cannot be read (the surfaces keep their glass, and the log says
    /// why).
    fn load(&self, ui: &Rc<Ui>) -> Result<()> {
        let id = self.chosen.borrow().current.clone();
        let same = self
            .shown
            .borrow()
            .as_ref()
            .map(|s| s.found.theme.id.clone())
            == id;
        if same {
            return Ok(());
        }
        let found = id.as_deref().and_then(|id| {
            let found = find(id);
            if found.is_none() {
                crate::log::error("theme", &format!("{id}: no such theme"));
            }
            found
        });
        let shown = match found {
            Some(found) => shown_of(ui, found, STILL_MAX)?,
            None => None,
        };
        *self.shown.borrow_mut() = shown;
        Ok(())
    }

    /// Whether a theme may show now.
    fn shows(&self) -> bool {
        !self.contrast.get()
    }

    fn live(&self) -> Vec<Rc<Backing>> {
        let mut backings = self.backings.borrow_mut();
        backings.retain(|b| b.strong_count() > 0);
        backings.iter().filter_map(Weak::upgrade).collect()
    }
}

/// Windows' glass state changed: high contrast hides the theme at once,
/// its end shows it again.
fn contrast_changed() {
    let Some(engine) = engine() else {
        return;
    };
    let Some(ui) = engine.ui.upgrade() else {
        return;
    };
    let contrast = ui.glass().is_ok_and(|g| g.state() == State::HighContrast);
    if engine.contrast.replace(contrast) == contrast {
        return;
    }
    for b in engine.live() {
        if let Err(e) = b.show(&ui, false) {
            crate::log::error("theme", &e);
        }
    }
}

/// Reduced motion turned on or off: a video asked for stops or plays.
fn motion_changed() {
    let Some(engine) = engine() else {
        return;
    };
    let Some(ui) = engine.ui.upgrade() else {
        return;
    };
    for b in engine.live() {
        if let Err(e) = b.follow_motion(&ui) {
            crate::log::error("theme", &e);
        }
    }
}

/// Follows the settings' choice of theme: every backing shows the new one,
/// cross-fading in 240 ms. Nothing to do while no surface has a backing.
pub fn follow(ui: &Rc<Ui>, themes: &Themes) -> Result<()> {
    let Some(engine) = engine() else {
        return Ok(());
    };
    if engine.ui.upgrade().is_none_or(|u| !Rc::ptr_eq(&u, ui)) || *engine.chosen.borrow() == *themes
    {
        return Ok(());
    }
    *engine.chosen.borrow_mut() = themes.clone();
    engine.load(ui)?;
    for b in engine.live() {
        b.show(ui, true)?;
    }
    Ok(())
}

/// The theme `id` was changed or taken away: what shows it shows it as it
/// is now.
pub fn changed(ui: &Rc<Ui>, id: &str) -> Result<()> {
    PINNED.with(|p| p.borrow_mut().retain(|(kept, _), _| kept != id));
    let Some(engine) = engine() else {
        return Ok(());
    };
    if engine.chosen.borrow().current.as_deref() != Some(id) {
        return Ok(());
    }
    engine.shown.borrow_mut().take();
    engine.load(ui)?;
    for b in engine.live() {
        b.show(ui, true)?;
    }
    Ok(())
}

/// The themes chosen: as the backings follow them, or as the settings
/// say while there is none.
pub fn themes() -> Themes {
    if let Some(engine) = engine() {
        return engine.chosen.borrow().clone();
    }
    vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir).themes)
        .unwrap_or_default()
}

/// The colours text takes over the theme a backing at `place` shows now,
/// its dimmest of its own `dimmest` (none: no theme there). Its scrim
/// aside, a look is the same at every size.
pub fn chosen_look(place: Place, dimmest: Rgb) -> Option<Look> {
    let engine = engine()?;
    if !engine.shows() || place == Place::Bar && !engine.chosen.borrow().on_bar {
        return None;
    }
    let shown = engine.shown.borrow().clone()?;
    Some(shown.found.theme.look(&[], Some(dimmest)))
}

/// What a surface hears when its theme's colours change (none: no theme).
type OnLook = Box<dyn Fn(Option<&Look>)>;

/// What a backing shows now.
struct Layer {
    shown: Rc<Shown>,
    holder: ContainerVisual,
    media: SpriteVisual,
    scrim: CompositionColorBrush,
    look: Look,
    /// The halftone screen's cell, when the theme has one.
    dots: Option<Surface>,
}

/// The video over a backing's still, while the island is open.
struct Video {
    player: MediaPlayer,
    _surface: MediaPlayerSurface,
    sprite: SpriteVisual,
    number: u64,
    /// Its first frame came: it shows over the still.
    shown: Cell<bool>,
}

/// What the backings show now (tests).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Probe {
    /// The theme loaded for them.
    pub theme: Option<String>,
    /// Backings showing it; playing its video; showing that video.
    pub showing: usize,
    pub playing: usize,
    pub video_shown: usize,
    /// Each backing's place and the sizes its scrim is made for.
    pub sizes: Vec<(Place, Vec<(f32, f32)>)>,
    /// Each backing showing the theme: its place and its scrim's colour.
    pub scrims: Vec<(Place, Rgb)>,
}

/// What the backings show now (tests).
pub fn probe() -> Probe {
    let Some(engine) = engine() else {
        return Probe::default();
    };
    let live = engine.live();
    let videos = || {
        live.iter()
            .filter_map(|b| b.video.borrow().as_ref().map(|v| v.shown.get()))
    };
    let theme = engine
        .shown
        .borrow()
        .as_ref()
        .map(|s| s.found.theme.id.clone());
    let probe = Probe {
        theme,
        showing: live.iter().filter(|b| b.shows()).count(),
        playing: videos().count(),
        video_shown: videos().filter(|&shown| shown).count(),
        sizes: live
            .iter()
            .map(|b| (b.place, b.sizes.borrow().clone()))
            .collect(),
        scrims: live
            .iter()
            .filter_map(|b| Some((b.place, b.look()?.scrim)))
            .collect(),
    };
    probe
}

/// How long the last cross-fade took, from its start to its end (tests).
pub fn last_fade() -> Option<Duration> {
    LAST_FADE.with(Cell::get)
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.player.Pause();
        let _ = self.player.Close();
        let _ = self
            .sprite
            .Parent()
            .and_then(|p| p.Children()?.Remove(&self.sprite));
    }
}

/// The theme behind one plate (see the module).
pub struct Backing {
    engine: Rc<Engine>,
    plate: Plate,
    place: Place,
    sizes: RefCell<Vec<(f32, f32)>>,
    dimmest: Rgb,
    on_look: OnLook,
    now: RefCell<Option<Layer>>,
    video: RefCell<Option<Video>>,
    /// The video asked for ([`Backing::play`]); it plays unless motion is
    /// reduced.
    asked: Cell<bool>,
    playing: Cell<bool>,
    /// The one theme it shows, whatever is chosen ([`Backing::pinned`]).
    pinned: Option<RefCell<Option<Rc<Shown>>>>,
    /// Whether it is to show a theme: a cross-fade that ends asks.
    themed: Rc<Cell<bool>>,
}

impl Backing {
    /// A backing for `plate`, at `place`, each of `sizes` (DIPs) in turn,
    /// drawing no text dimmer than `dimmest`; `on_look` hears what the
    /// surface draws its text and accent with (none: no theme). Shows the
    /// chosen theme at once.
    pub fn new(
        ui: &Rc<Ui>,
        themes: &Themes,
        plate: &Plate,
        place: Place,
        sizes: &[(f32, f32)],
        dimmest: Rgb,
        on_look: impl Fn(Option<&Look>) + 'static,
    ) -> Result<Rc<Backing>> {
        Self::make(ui, themes, plate, place, sizes, dimmest, on_look, None)
    }

    /// A backing that shows the theme `theme` (none: no theme), whatever
    /// is chosen, still: a kit's card shows its theme (`04` S7).
    pub fn pinned(
        ui: &Rc<Ui>,
        theme: Option<&str>,
        plate: &Plate,
        place: Place,
        sizes: &[(f32, f32)],
        dimmest: Rgb,
    ) -> Result<Rc<Backing>> {
        let shown = match theme {
            Some(id) => pinned_shown(ui, id)?,
            None => None,
        };
        Self::of(ui, shown.map(Still).as_ref(), plate, place, sizes, dimmest)
    }

    /// A backing that shows `still` (none: no theme) until it is given
    /// another ([`Backing::set_still`]).
    pub fn of(
        ui: &Rc<Ui>,
        still: Option<&Still>,
        plate: &Plate,
        place: Place,
        sizes: &[(f32, f32)],
        dimmest: Rgb,
    ) -> Result<Rc<Backing>> {
        Self::make(
            ui,
            &themes(),
            plate,
            place,
            sizes,
            dimmest,
            |_| {},
            Some(still.map(|s| Rc::clone(&s.0))),
        )
    }

    /// Shows `still` in place of the one it was made with, at once.
    pub fn set_still(&self, ui: &Rc<Ui>, still: Option<&Still>) -> Result<()> {
        let Some(pinned) = &self.pinned else {
            return Ok(());
        };
        *pinned.borrow_mut() = still.map(|s| Rc::clone(&s.0));
        self.show(ui, false)
    }

    #[allow(clippy::too_many_arguments)]
    fn make(
        ui: &Rc<Ui>,
        themes: &Themes,
        plate: &Plate,
        place: Place,
        sizes: &[(f32, f32)],
        dimmest: Rgb,
        on_look: impl Fn(Option<&Look>) + 'static,
        pinned: Option<Option<Rc<Shown>>>,
    ) -> Result<Rc<Backing>> {
        let engine = Engine::get(ui, themes)?;
        let backing = Rc::new(Backing {
            engine: Rc::clone(&engine),
            plate: plate.clone(),
            place,
            sizes: RefCell::new(sizes.to_vec()),
            dimmest,
            on_look: Box::new(on_look),
            now: RefCell::default(),
            video: RefCell::default(),
            asked: Cell::new(false),
            playing: Cell::new(false),
            pinned: pinned.map(RefCell::new),
            themed: Rc::default(),
        });
        {
            let mut backings = engine.backings.borrow_mut();
            backings.retain(|b| b.strong_count() > 0);
            backings.push(Rc::downgrade(&backing));
        }
        backing.show(ui, false)?;
        Ok(backing)
    }

    /// The theme it shows, if any.
    pub fn look(&self) -> Option<Look> {
        self.now.borrow().as_ref().map(|l| l.look)
    }

    /// Whether a theme shows (its glass hidden).
    pub fn shows(&self) -> bool {
        self.now.borrow().is_some()
    }

    fn wanted(&self) -> Option<Rc<Shown>> {
        if let Some(pinned) = &self.pinned {
            return pinned.borrow().clone().filter(|_| self.engine.shows());
        }
        if !self.engine.shows() || self.place == Place::Bar && !self.engine.chosen.borrow().on_bar {
            return None;
        }
        self.engine.shown.borrow().clone()
    }

    /// The surface's sizes changed: the scrim follows what it shows.
    /// Whether the look changed (`on_look` heard it).
    pub fn set_sizes(&self, sizes: &[(f32, f32)]) -> Result<bool> {
        *self.sizes.borrow_mut() = sizes.to_vec();
        let Some(shown) = self.wanted() else {
            return Ok(false);
        };
        let look = shown.found.theme.look(sizes, Some(self.dimmest));
        let changed = {
            let mut now = self.now.borrow_mut();
            match now.as_mut() {
                Some(layer) if layer.look != look => {
                    layer.look = look;
                    layer.scrim.SetColor(colour(look.scrim, look.scrim_alpha))?;
                    true
                }
                _ => false,
            }
        };
        if changed {
            (self.on_look)(Some(&look));
        }
        Ok(changed)
    }

    /// Plays the video (a video theme on the open island, no game in
    /// front) or lets it go. With Windows' animation effects off it stays
    /// the still (`02` §5: reduced motion has no movement but a fade).
    pub fn play(&self, ui: &Rc<Ui>, on: bool) -> Result<()> {
        self.asked.set(on);
        self.follow_motion(ui)
    }

    /// Plays as asked, unless motion is reduced now.
    fn follow_motion(&self, ui: &Rc<Ui>) -> Result<()> {
        let on = self.asked.get() && !ui.motion().reduced();
        if self.playing.replace(on) == on {
            return Ok(());
        }
        if on {
            self.start_video(ui)
        } else {
            self.video.borrow_mut().take();
            Ok(())
        }
    }

    /// Whether a video plays behind it now.
    pub fn video_playing(&self) -> bool {
        self.video.borrow().is_some()
    }

    fn start_video(&self, ui: &Rc<Ui>) -> Result<()> {
        self.video.borrow_mut().take();
        let Some(shown) = self.wanted() else {
            return Ok(());
        };
        if shown.found.theme.media.kind != Kind::Video {
            return Ok(());
        }
        let now = self.now.borrow();
        let Some(layer) = now.as_ref() else {
            return Ok(());
        };
        let path = media_file(&shown.found).map_err(fail)?;
        let c = ui.compositor();
        let player = MediaPlayer::new()?;
        // Not one of Windows' media sessions (its flyout, the island's
        // media page).
        player.CommandManager()?.SetIsEnabled(false)?;
        player.SetIsMuted(true)?;
        player.SetIsLoopingEnabled(true)?;
        player.SetSource(&MediaSource::CreateFromStream(
            &file_stream(&path)?,
            &HSTRING::from(super::theme_media::content_type(
                &shown.found.theme.media.file,
            )),
        )?)?;
        // The surface as large as the video: a surface of another shape
        // gets the video letterboxed into it, its bands shown.
        player.SetSurfaceSize(Size {
            Width: shown.found.theme.media.width as f32,
            Height: shown.found.theme.media.height as f32,
        })?;
        let surface = player.GetSurface(c)?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface.CompositionSurface()?)?;
        let sprite = c.CreateSpriteVisual()?;
        sprite.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        sprite.SetBrush(&media_brush(
            ui,
            &shown.found.theme,
            brush,
            &sprite,
            layer.dots.as_ref(),
        )?)?;
        // Over the still, unseen until the first frame shows.
        sprite.SetOpacity(0.0)?;
        layer
            .holder
            .Children()?
            .InsertAbove(&sprite, &layer.media)?;
        let number = NEXT_VIDEO.with(|n| {
            n.set(n.get() + 1);
            n.get()
        });
        let poster = ui.poster()?;
        player
            .PlaybackSession()?
            .PlaybackStateChanged(&TypedEventHandler::new(
                move |session: Ref<MediaPlaybackSession>, _| {
                    let playing = session
                        .as_ref()
                        .and_then(|s| s.PlaybackState().ok())
                        .is_some_and(|s| s == MediaPlaybackState::Playing);
                    if playing {
                        poster.post_quiet(move || video_showing(number));
                    }
                    Ok(())
                },
            ))?;
        player.Play()?;
        drop(now);
        *self.video.borrow_mut() = Some(Video {
            player,
            _surface: surface,
            sprite,
            number,
            shown: Cell::new(false),
        });
        Ok(())
    }

    /// Shows the theme wanted now, cross-fading from what showed when
    /// `fade`.
    fn show(&self, ui: &Rc<Ui>, fade: bool) -> Result<()> {
        let wanted = self.wanted();
        let same = match (&wanted, self.now.borrow().as_ref()) {
            (Some(w), Some(l)) => Rc::ptr_eq(w, &l.shown),
            (None, None) => true,
            _ => false,
        };
        if same {
            return Ok(());
        }
        self.themed.set(wanted.is_some());
        let playing = self.playing.get();
        self.video.borrow_mut().take();
        let old = self.now.borrow_mut().take();
        let seconds = if ui.motion().reduced() {
            REDUCED_FADE
        } else {
            core::CROSS_FADE
        };
        let started = Instant::now();
        let ended = move || {
            let _ = LAST_FADE.try_with(|f| f.set(Some(started.elapsed())));
        };
        match wanted {
            Some(shown) => {
                let layer = self.layer(ui, &shown)?;
                let holder = layer.holder.clone();
                self.plate.backing().Children()?.InsertAtTop(&holder)?;
                let look = layer.look;
                *self.now.borrow_mut() = Some(layer);
                (self.on_look)(Some(&look));
                if fade {
                    holder.SetOpacity(0.0)?;
                    let plate = self.plate.clone();
                    let themed = Rc::clone(&self.themed);
                    let motion = ui.motion();
                    let ui2 = Rc::clone(ui);
                    motion.batch(
                        || {
                            let a = motion.keyframes(seconds, &[(0.0, 0.0), (1.0, 1.0)])?;
                            holder.StartAnimation(&HSTRING::from("Opacity"), &a)
                        },
                        move || {
                            if let Some(old) = old {
                                let _ = plate
                                    .backing()
                                    .Children()
                                    .and_then(|c| c.Remove(&old.holder));
                            }
                            // Taken off meanwhile, the glass stays.
                            if themed.get() {
                                let _ = plate.show_glass(&ui2, false);
                            }
                            ended();
                        },
                    )?;
                } else {
                    if let Some(old) = old {
                        self.plate.backing().Children()?.Remove(&old.holder)?;
                    }
                    self.plate.show_glass(ui, false)?;
                }
                if playing {
                    self.start_video(ui)?;
                }
            }
            None => {
                self.plate.show_glass(ui, true)?;
                (self.on_look)(None);
                if let Some(old) = old {
                    if fade {
                        let motion = ui.motion();
                        let plate = self.plate.clone();
                        let holder = old.holder.clone();
                        motion.batch(
                            || {
                                let a = motion.keyframes(seconds, &[(1.0, 0.0)])?;
                                holder.StartAnimation(&HSTRING::from("Opacity"), &a)
                            },
                            move || {
                                let _ = plate
                                    .backing()
                                    .Children()
                                    .and_then(|c| c.Remove(&old.holder));
                                ended();
                            },
                        )?;
                    } else {
                        self.plate.backing().Children()?.Remove(&old.holder)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// The visuals of `shown` for this backing: the media (on its shade
    /// when in halftone), the vignette, the scrim.
    fn layer(&self, ui: &Rc<Ui>, shown: &Rc<Shown>) -> Result<Layer> {
        let t = &shown.found.theme;
        let c = ui.compositor();
        let fill =
            |sprite: &SpriteVisual| sprite.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 });
        let holder = c.CreateContainerVisual()?;
        holder.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        let children = holder.Children()?;
        if t.halftone {
            let shade = c.CreateSpriteVisual()?;
            fill(&shade)?;
            shade.SetBrush(&c.CreateColorBrushWithColor(colour(t.colours.shade, 1.0))?)?;
            children.InsertAtTop(&shade)?;
        }
        let dots = if t.halftone { Some(dots(ui)?) } else { None };
        let media = c.CreateSpriteVisual()?;
        fill(&media)?;
        let surface: ICompositionSurface = shown.still.brush().Surface()?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface)?;
        media.SetBrush(&media_brush(ui, t, brush, &media, dots.as_ref())?)?;
        children.InsertAtTop(&media)?;
        if t.vignette > 0.0 {
            let v = c.CreateSpriteVisual()?;
            fill(&v)?;
            let g = c.CreateRadialGradientBrush()?;
            g.SetEllipseCenter(Vector2 { X: 0.5, Y: 0.5 })?;
            g.SetEllipseRadius(Vector2 { X: 0.75, Y: 0.75 })?;
            let stops = g.ColorStops()?;
            stops.Append(
                &c.CreateColorGradientStopWithOffsetAndColor(0.5, colour([0, 0, 0], 0.0))?,
            )?;
            stops.Append(
                &c.CreateColorGradientStopWithOffsetAndColor(1.0, colour([0, 0, 0], t.vignette))?,
            )?;
            v.SetBrush(&g)?;
            children.InsertAtTop(&v)?;
        }
        let look = t.look(&self.sizes.borrow(), Some(self.dimmest));
        let scrim = c.CreateColorBrushWithColor(colour(look.scrim, look.scrim_alpha))?;
        let over = c.CreateSpriteVisual()?;
        fill(&over)?;
        over.SetBrush(&scrim)?;
        children.InsertAtTop(&over)?;
        Ok(Layer {
            shown: Rc::clone(shown),
            holder,
            media,
            scrim,
            look,
            dots,
        })
    }
}

impl Drop for Backing {
    fn drop(&mut self) {
        self.video.get_mut().take();
    }
}

/// The video of number `number` shows its first frame: it comes in over
/// the still (the same picture: the still is the loop's first frame).
fn video_showing(number: u64) {
    let Some(ui) = Ui::current() else {
        return;
    };
    let Some(engine) = engine() else {
        return;
    };
    for b in engine.live() {
        let video = b.video.borrow();
        let Some(v) = video.as_ref().filter(|v| v.number == number) else {
            continue;
        };
        v.shown.set(true);
        let motion = ui.motion();
        let shown = motion
            .keyframes(VIDEO_IN, &[(1.0, 1.0)])
            .and_then(|a| v.sprite.StartAnimation(&HSTRING::from("Opacity"), &a));
        if let Err(e) = shown {
            crate::log::error("theme", &e);
        }
    }
}

/// A theme's media as a surface's brush: it covers the surface, its focus
/// at the same fraction of both, `zoom` times larger round it; through a
/// halftone screen when the theme asks.
fn media_brush(
    ui: &Rc<Ui>,
    t: &Theme,
    brush: CompositionSurfaceBrush,
    sprite: &SpriteVisual,
    dots: Option<&Surface>,
) -> Result<CompositionBrush> {
    brush.SetStretch(CompositionStretch::UniformToFill)?;
    brush.SetHorizontalAlignmentRatio(t.focus[0])?;
    brush.SetVerticalAlignmentRatio(t.focus[1])?;
    if t.zoom != 1.0 {
        brush.SetScale(Vector2 {
            X: t.zoom,
            Y: t.zoom,
        })?;
        let centre = ui.motion().expression(
            &format!(
                "Vector2(s.Size.X * {:.4}, s.Size.Y * {:.4})",
                t.focus[0], t.focus[1]
            ),
            &[("s", &sprite.cast::<CompositionObject>()?)],
        )?;
        brush.StartAnimation(&HSTRING::from("CenterPoint"), &centre)?;
    }
    let Some(dots) = dots else {
        return brush.cast();
    };
    let graph = effects::composite(
        "Halftone",
        Mode::DestinationIn,
        vec![
            effects::source("Media")?,
            effects::tiled("Screen", effects::source("Dots")?)?,
        ],
    )?;
    let c = ui.compositor();
    let effect = c
        .CreateEffectFactory(&graph.cast::<effects::Graph>()?)?
        .CreateBrush()?;
    effect.SetSourceParameter(&HSTRING::from("Media"), &brush)?;
    effect.SetSourceParameter(&HSTRING::from("Dots"), dots.brush())?;
    effect.cast()
}

/// One cell of the halftone screen at 45°: a dot in its middle and a
/// quarter of one at each corner.
fn dots(ui: &Rc<Ui>) -> Result<Surface> {
    let cell = HALFTONE_CELL;
    let surface = ui.surfaces().create(
        Size {
            Width: cell,
            Height: cell,
        },
        1.0,
        Box::new(move |dc, size| {
            let r = size.Width * 0.3;
            // SAFETY: drawn on the context between its BeginDraw and
            // EndDraw, with a brush made from it.
            unsafe {
                let white =
                    dc.CreateSolidColorBrush(&d2d(vanta_ui::tokens::halftone::MASK), None)?;
                for (x, y) in [(0.5, 0.5), (0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                X: x * size.Width,
                                Y: y * size.Height,
                            },
                            radiusX: r,
                            radiusY: r,
                        },
                        &white,
                    );
                }
            }
            Ok(())
        }),
    )?;
    let brush = surface.brush();
    brush.SetStretch(CompositionStretch::None)?;
    brush.SetHorizontalAlignmentRatio(0.0)?;
    brush.SetVerticalAlignmentRatio(0.0)?;
    Ok(surface)
}

fn colour(rgb: Rgb, alpha: f32) -> Color {
    Color {
        A: (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        R: rgb[0],
        G: rgb[1],
        B: rgb[2],
    }
}

/// Gives `sprite`'s drawing its 1-pixel soft shadow over a theme.
pub fn text_shadow(ui: &Ui, sprite: &SpriteVisual, on: bool) -> Result<()> {
    vanta_ui::widgets::text_shadow(ui, sprite, on)
}

/// The dimmest colour a surface's own text takes (a theme's scrim lies
/// under it): the secondary text's. What would be dimmer there (a status
/// colour, a reading's own, the island's page dots) is drawn lighter
/// (`vanta_ui::tokens::over_theme`). One for the overlay's plate and the
/// open island, so the island grows from the plate in the plate's colours.
pub fn dimmest() -> Rgb {
    let c = vanta_ui::tokens::TEXT_SECONDARY.get(vanta_ui::tokens::Theme::Dark);
    [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_ui::tokens::{
        over_theme, status, Theme as Light, DANGER, OK, TEXT_PRIMARY, TEXT_SECONDARY,
        TEXT_TERTIARY, WARN,
    };

    use super::super::clock::DATE_DIMMEST;
    use super::super::tokens::island;

    /// A file that a scanner holds as the theme goes for good is deleted
    /// when it is let go, and one left by a VANTA that ended is not kept
    /// for ever.
    #[test]
    fn a_removed_themes_file_goes_even_when_it_is_held() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let dir = std::env::temp_dir().join(format!("vanta-removed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let named = |name: &str| dir.join(format!("{name}.{}", core::EXTENSION));
        let kept = named("mine-0");
        std::fs::write(&kept, b"a theme").unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&kept)
            .unwrap();
        drop(Removed {
            id: "mine".into(),
            file: named("mine"),
            kept: kept.clone(),
        });
        assert!(kept.exists(), "it is held");
        drop(held);
        let began = std::time::Instant::now();
        while kept.exists() && began.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!kept.exists());

        let (left, other) = (named("old-3"), dir.join("notes.txt"));
        std::fs::write(&left, b"a theme").unwrap();
        std::fs::write(&other, b"not ours").unwrap();
        clear(&dir);
        assert!(!left.exists() && other.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// VANTA's own themes, and the personal pack when it is there.
    fn bundled() -> Vec<Found> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files: Vec<PathBuf> = std::fs::read_dir(root.join("assets/themes"))
            .expect("assets/themes")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == core::EXTENSION))
            .collect();
        files.sort();
        let personal = root.join("_dev/VANTA-themes-personal.vantatheme");
        if personal.exists() {
            files.push(personal);
        }
        let mut found = Vec::new();
        for file in files {
            let pack = read_pack(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
            found.extend(pack.themes.into_iter().map(|theme| Found {
                file: file.clone(),
                theme,
                own: true,
            }));
        }
        found
    }

    fn rgb(c: vanta_ui::tokens::Color) -> Rgb {
        [c.r, c.g, c.b].map(|v| (v * 255.0).round() as u8)
    }

    /// `over` at `alpha` over `under`, as the compositor blends them.
    fn blend(over: Rgb, alpha: f32, under: Rgb) -> Rgb {
        let m = |a: u8, b: u8| (f32::from(a) * alpha + f32::from(b) * (1.0 - alpha)).round() as u8;
        [
            m(over[0], under[0]),
            m(over[1], under[1]),
            m(over[2], under[2]),
        ]
    }

    /// A surface and what it draws over the theme.
    struct Surface {
        name: &'static str,
        /// The sizes it shows the theme at together (the island at rest
        /// and open), DIPs.
        sizes: Vec<Vec<(f32, f32)>>,
        dimmest: Rgb,
        /// Its text's colours over the look (and the ground, for text
        /// drawn part see-through).
        text: fn(&Look, Rgb) -> Vec<Rgb>,
        /// Its controls' colours.
        controls: fn(&Look) -> Vec<Rgb>,
    }

    fn sweep(widths: &[f32], heights: &[f32]) -> Vec<(f32, f32)> {
        widths
            .iter()
            .flat_map(|&w| heights.iter().map(move |&h| (w, h)))
            .collect()
    }

    /// Every size each surface takes: the plates from a pill of one
    /// reading to a column of them, the island's at rest with its panel
    /// open, the clock on every bar depth, the bar on every screen.
    fn surfaces() -> Vec<Surface> {
        // The dark tokens the island, the bar and the overlay's warnings
        // draw with, and the colours a reading may have of its own.
        fn own(_: &Look, _: Rgb) -> Vec<Rgb> {
            let dark = Light::Dark;
            let mut all = vec![
                rgb(TEXT_PRIMARY.get(dark)),
                rgb(TEXT_SECONDARY.get(dark)),
                rgb(over_theme(status(DANGER, dark))),
                rgb(over_theme(status(WARN, dark))),
                rgb(over_theme(status(OK, dark))),
            ];
            all.extend(
                super::super::aesthetics_look::COLOURS
                    .iter()
                    .map(|(c, _)| rgb(over_theme(super::super::bar_parts::colour(*c, 1.0)))),
            );
            all
        }
        let plates = sweep(
            &[40.0, 60.0, 90.0, 135.0, 200.0, 300.0, 450.0, 675.0, 960.0],
            &[20.0, 28.0, 40.0, 56.0, 80.0, 112.0, 160.0],
        );
        let open = [
            (island::WIDTH, island::HEIGHT),
            (island::WIDTH, island::HEIGHT + 20.0),
        ];
        vec![
            Surface {
                name: "overlay",
                sizes: plates.iter().map(|&s| vec![s]).collect(),
                dimmest: dimmest(),
                text: |l, g| {
                    let mut c = own(l, g);
                    c.extend([l.text, l.secondary]);
                    c
                },
                controls: |_| Vec::new(),
            },
            Surface {
                name: "island",
                sizes: plates
                    .iter()
                    .flat_map(|&rest| open.iter().map(move |&o| vec![rest, o]))
                    .collect(),
                dimmest: dimmest(),
                text: own,
                // The accent, and the page dots not current.
                controls: |l| vec![l.accent, rgb(over_theme(TEXT_TERTIARY.get(Light::Dark)))],
            },
            Surface {
                name: "clock",
                sizes: sweep(
                    &[40.0, 60.0, 90.0, 135.0, 200.0, 300.0],
                    &[24.0, 32.0, 40.0, 48.0, 56.0, 64.0, 72.0],
                )
                .into_iter()
                .map(|s| vec![s])
                .collect(),
                dimmest: DATE_DIMMEST,
                // The time, and the date at 72 % over the ground.
                text: |l, g| vec![l.text, blend(l.text, 0.72, g)],
                controls: |l| vec![l.accent],
            },
            Surface {
                name: "bar",
                sizes: sweep(
                    &[800.0, 1024.0, 1366.0, 1920.0, 2560.0, 3840.0],
                    &[24.0, 32.0, 40.0, 48.0, 56.0, 64.0, 72.0],
                )
                .into_iter()
                .map(|s| vec![s])
                .collect(),
                dimmest: dimmest(),
                text: own,
                controls: |l| vec![l.accent],
            },
        ]
    }

    /// Every colour `s` draws stands against `ground` as `02` asks.
    /// Asserts the contrast of what `s` draws on `ground`; the lowest
    /// text and control ratios seen so far in `worst`.
    fn holds(s: &Surface, look: &Look, ground: Rgb, what: &str, worst: &mut (f32, f32)) {
        for c in (s.text)(look, ground) {
            let r = core::contrast(c, ground);
            assert!(
                r >= core::TEXT_CONTRAST,
                "{what}: text {c:?} on {ground:?} is {r:.2}:1"
            );
            worst.0 = worst.0.min(r);
        }
        for c in (s.controls)(look) {
            let r = core::contrast(c, ground);
            assert!(
                r >= core::CONTROL_CONTRAST,
                "{what}: control {c:?} on {ground:?} is {r:.2}:1"
            );
            worst.1 = worst.1.min(r);
        }
    }

    /// The theme's still, its pixels and size.
    fn still(found: &Found) -> (Vec<Rgb>, u32, u32) {
        let bytes = file_of(found, &found.theme.still, MEDIA_MAX).expect("still");
        let picture = image::load_from_memory(&bytes).expect("decodes").to_rgb8();
        let (w, h) = picture.dimensions();
        (picture.pixels().map(|p| p.0).collect(), w, h)
    }

    /// The lightest the scrim leaves of what `crop` shows of the still,
    /// pixel by pixel.
    fn lightest_shown(
        pixels: &[Rgb],
        size: (u32, u32),
        media: (u32, u32),
        crop: &core::Crop,
        look: &Look,
    ) -> Rgb {
        let k = size.0 as f32 / media.0 as f32;
        let x0 = (crop.x * k).floor() as u32;
        let y0 = (crop.y * k).floor() as u32;
        let x1 = (((crop.x + crop.w) * k).ceil() as u32).min(size.0);
        let y1 = (((crop.y + crop.h) * k).ceil() as u32).min(size.1);
        // Each channel's share of the luminance, by its value.
        let share: Vec<[f32; 3]> = (0..=255u8)
            .map(|v| {
                [
                    core::luminance([v, 0, 0]),
                    core::luminance([0, v, 0]),
                    core::luminance([0, 0, v]),
                ]
            })
            .collect();
        let mut worst = (f32::MIN, [0, 0, 0]);
        for y in y0..y1 {
            for x in x0..x1 {
                let shown = blend(
                    look.scrim,
                    look.scrim_alpha,
                    pixels[(y * size.0 + x) as usize],
                );
                let l = share[usize::from(shown[0])][0]
                    + share[usize::from(shown[1])][1]
                    + share[usize::from(shown[2])][2];
                if l > worst.0 {
                    worst = (l, shown);
                }
            }
        }
        worst.1
    }

    /// `04` S6: every bundled theme, at every size of every surface,
    /// keeps text at 4.5:1 and controls at 3:1 over the lightest part of
    /// what that surface shows: over every frame (the theme's grid of
    /// each cell's lightest) and, pixel by pixel, over its still.
    #[test]
    fn every_theme_keeps_text_and_controls_clear_on_every_surface() {
        let themes = bundled();
        assert!(themes.len() >= 8, "the eight originals");
        for found in &themes {
            stays_clear(&found.theme, &still(found));
        }
    }

    /// Asserts that `t`, whose still is `still`, keeps text and controls
    /// clear at every size of every surface.
    fn stays_clear(t: &Theme, (pixels, w, h): &(Vec<Rgb>, u32, u32)) {
        let media = (t.media.width, t.media.height);
        let mut worst = (f32::MAX, f32::MAX);
        for s in surfaces() {
            for (n, together) in s.sizes.iter().enumerate() {
                let look = t.look(together, Some(s.dimmest));
                for &(sw, sh) in together {
                    let crop = t.crop(sw, sh);
                    let what = format!("{} {} {sw}x{sh}", t.id, s.name);
                    let cell = t.grid.lightest(&crop, media);
                    let ground = blend(look.scrim, look.scrim_alpha, [cell; 3]);
                    holds(&s, &look, ground, &what, &mut worst);
                    // Pixel by pixel at a few sizes (the sweep's ends and
                    // middle): the grid rounds to cells.
                    if n % 7 == 0 {
                        let ground = lightest_shown(pixels, (*w, *h), media, &crop, &look);
                        holds(&s, &look, ground, &format!("{what} (still)"), &mut worst);
                    }
                }
            }
        }
        eprintln!(
            "{}: text {:.2}:1, controls {:.2}:1 at worst",
            t.id, worst.0, worst.1
        );
    }

    /// `04` S6, for the user's own pictures: whatever they show and
    /// however they are framed, text and controls stay as clear as on
    /// VANTA's themes.
    #[test]
    fn a_picture_of_the_users_keeps_them_clear_too() {
        let dir = std::env::temp_dir().join(format!("vanta-own-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (w, h) = (480, 320);
        type Dot = fn(u32, u32) -> Rgb;
        let pictures: [(&str, Dot); 5] = [
            ("white", |_, _| [255, 255, 255]),
            ("black", |_, _| [0, 0, 0]),
            ("lines", |x, y| {
                if x % 40 == 0 || y % 40 == 0 {
                    [255, 255, 255]
                } else {
                    [8, 10, 24]
                }
            }),
            ("noise", |x, y| {
                let v = (x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(1_597_334_677)) >> 7;
                [v as u8, (v >> 8) as u8, (v >> 16) as u8]
            }),
            ("yellow", |x, _| [255, 230, (x / 4) as u8]),
        ];
        for (name, dot) in pictures {
            let file = dir.join(format!("{name}.png"));
            image::RgbImage::from_fn(w, h, |x, y| image::Rgb(dot(x, y)))
                .save(&file)
                .unwrap();
            let made = super::super::theme_media::read(&file, &mut |_| true).unwrap();
            let shown = image::load_from_memory(&made.still).unwrap().to_rgb8();
            let still = (shown.pixels().map(|p| p.0).collect(), w, h);
            for (focus, zoom) in [([0.5, 0.5], 1.0), ([0.0, 1.0], 2.0), ([0.81, 0.13], 4.0)] {
                let t = Theme {
                    focus,
                    zoom,
                    ..made.theme.clone()
                };
                stays_clear(&t, &still);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The watchers Windows' settings call find no engine once the
    /// thread's locals are going, and do nothing: the overlay's animations
    /// end as its state is dropped and call the motion watcher then (it
    /// aborted the process). A local made first is dropped last.
    #[test]
    fn a_watcher_called_as_its_thread_ends_does_nothing() {
        struct Late;
        impl Drop for Late {
            fn drop(&mut self) {
                motion_changed();
                contrast_changed();
            }
        }
        thread_local! {
            static LATE: Late = const { Late };
        }
        std::thread::spawn(|| {
            LATE.with(|_| ());
            assert!(engine().is_none());
        })
        .join()
        .expect("the thread ended without a panic");
    }
}
