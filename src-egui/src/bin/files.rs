//! VANTA Files: a fast file manager in VANTA's look. Folders are read on a
//! thread, so a slow drive never freezes the window; copying, moving and
//! deleting go through Windows' own file operations (with its progress
//! window, its Recycle Bin and its undo).
//!
//! Started with a folder (`vanta-files.exe "C:\Users"`) or with nothing
//! (This PC). Turned on as Windows' default folder window from VANTA's
//! Tweaks page; turning it off there gives File Explorer its place back.

#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(unsafe_code)]

use eframe::egui;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

const BG: egui::Color32 = egui::Color32::from_rgb(20, 21, 25);
const SIDE: egui::Color32 = egui::Color32::from_rgb(26, 27, 32);
const ROW_HOVER: egui::Color32 = egui::Color32::from_rgb(36, 38, 45);
const ROW_SEL: egui::Color32 = egui::Color32::from_rgb(52, 56, 70);
const TEXT: egui::Color32 = egui::Color32::from_rgb(232, 234, 240);
const SUB: egui::Color32 = egui::Color32::from_rgb(145, 150, 162);
const LINE: egui::Color32 = egui::Color32::from_rgb(42, 44, 52);
const ACCENT: egui::Color32 = egui::Color32::from_rgb(170, 178, 196);

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    kind: String,
    hidden: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Name,
    Modified,
    Kind,
    Size,
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Details,
    Icons,
}

/// What a folder holds, read on a thread.
#[derive(Default)]
struct Listing {
    entries: Option<Vec<Entry>>,
    error: Option<String>,
}

/// Search results so far, and whether the search ended.
type SearchSlot = Arc<Mutex<(Vec<Entry>, bool)>>;
/// Thumbnails read on threads, waiting to become textures.
type ThumbQueue = Arc<Mutex<Vec<(PathBuf, Option<(Vec<u8>, u32, u32)>)>>>;

struct Tab {
    /// `None` is This PC.
    path: Option<PathBuf>,
    back: Vec<Option<PathBuf>>,
    forward: Vec<Option<PathBuf>>,
    listing: Arc<Mutex<Listing>>,
    selected: Vec<PathBuf>,
    anchor: Option<usize>,
    filter: String,
    editing_path: Option<String>,
    renaming: Option<(PathBuf, String)>,
    /// Search results under this folder (by name), while searching.
    search: Option<SearchSlot>,
}

impl Tab {
    fn new(path: Option<PathBuf>, ctx: &egui::Context) -> Self {
        let mut t = Self {
            path: None,
            back: Vec::new(),
            forward: Vec::new(),
            listing: Arc::new(Mutex::new(Listing::default())),
            selected: Vec::new(),
            anchor: None,
            filter: String::new(),
            editing_path: None,
            renaming: None,
            search: None,
        };
        t.load(path, ctx);
        t
    }

    fn title(&self) -> String {
        match &self.path {
            None => "This PC".into(),
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.to_string_lossy().to_string()),
        }
    }

    fn load(&mut self, path: Option<PathBuf>, ctx: &egui::Context) {
        self.path = path.clone();
        self.selected.clear();
        self.anchor = None;
        self.filter.clear();
        self.search = None;
        self.renaming = None;
        let listing = Arc::new(Mutex::new(Listing::default()));
        self.listing = Arc::clone(&listing);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let result = match &path {
                None => Ok(drives()),
                Some(p) => read_dir(p),
            };
            let mut l = listing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match result {
                Ok(v) => l.entries = Some(v),
                Err(e) => {
                    l.entries = Some(Vec::new());
                    l.error = Some(e);
                }
            }
            ctx.request_repaint();
        });
    }

    fn go(&mut self, path: Option<PathBuf>, ctx: &egui::Context) {
        if path == self.path {
            return;
        }
        self.back.push(self.path.clone());
        self.forward.clear();
        self.load(path, ctx);
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        let keep = self.selected.clone();
        self.load(self.path.clone(), ctx);
        self.selected = keep;
    }
}

fn kind_of(path: &Path, dir: bool) -> String {
    if dir {
        return "Folder".into();
    }
    match path.extension() {
        Some(e) => format!("{} file", e.to_string_lossy().to_uppercase()),
        None => "File".into(),
    }
}

fn read_dir(p: &Path) -> Result<Vec<Entry>, String> {
    let rd = std::fs::read_dir(p).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let path = e.path();
        let meta = e.metadata().ok();
        let dir = meta.as_ref().is_some_and(std::fs::Metadata::is_dir);
        #[cfg(windows)]
        let hidden = {
            use std::os::windows::fs::MetadataExt;
            meta.as_ref()
                .is_some_and(|m| m.file_attributes() & 0x2 != 0 || m.file_attributes() & 0x4 != 0)
        };
        #[cfg(not(windows))]
        let hidden = false;
        out.push(Entry {
            name: e.file_name().to_string_lossy().to_string(),
            size: if dir {
                0
            } else {
                meta.as_ref().map_or(0, std::fs::Metadata::len)
            },
            modified: meta.as_ref().and_then(|m| m.modified().ok()),
            kind: kind_of(&path, dir),
            dir,
            hidden,
            path,
        });
    }
    Ok(out)
}

fn drives() -> Vec<Entry> {
    let mut out = Vec::new();
    for l in b'A'..=b'Z' {
        let root = format!("{}:\\", l as char);
        let p = PathBuf::from(&root);
        if p.exists() {
            out.push(Entry {
                name: format!("{} ({}:)", drive_label(&root), l as char),
                path: p,
                dir: true,
                size: 0,
                modified: None,
                kind: "Drive".into(),
                hidden: false,
            });
        }
    }
    out
}

#[cfg(windows)]
fn drive_label(root: &str) -> String {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetVolumeInformationW;
    let mut name = [0u16; 64];
    // SAFETY: a root path and a sized buffer.
    let ok = unsafe {
        GetVolumeInformationW(
            &HSTRING::from(root),
            Some(&mut name),
            None,
            None,
            None,
            None,
        )
    }
    .is_ok();
    let end = name.iter().position(|&c| c == 0).unwrap_or(0);
    let label = String::from_utf16_lossy(&name[..end]);
    if ok && !label.is_empty() {
        label
    } else {
        "Local Disk".into()
    }
}

#[cfg(not(windows))]
fn drive_label(_: &str) -> String {
    "Disk".into()
}

/// Free and total bytes of the drive holding `p`.
#[cfg(windows)]
fn space(p: &Path) -> Option<(u64, u64)> {
    use windows::core::HSTRING;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let (mut free, mut total) = (0u64, 0u64);
    // SAFETY: plain out values.
    unsafe {
        GetDiskFreeSpaceExW(
            &HSTRING::from(p.as_os_str()),
            None,
            Some(&mut total),
            Some(&mut free),
        )
    }
    .ok()?;
    Some((free, total))
}

#[cfg(not(windows))]
fn space(_: &Path) -> Option<(u64, u64)> {
    None
}

fn human(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e12 {
        format!("{:.1} TB", b / 1e12)
    } else if b >= 1e9 {
        format!("{:.1} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} MB", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} KB", b / 1e3)
    } else {
        format!("{bytes} B")
    }
}

/// Opens a file with its program (Windows decides which).
fn shell_open(p: &Path) {
    #[cfg(windows)]
    {
        use windows::core::{w, HSTRING};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        // SAFETY: a path string alive for the call.
        unsafe {
            ShellExecuteW(
                None,
                w!("open"),
                &HSTRING::from(p.as_os_str()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}

/// Windows' own Properties window for a file or folder.
fn shell_properties(p: &Path) {
    #[cfg(windows)]
    {
        use windows::core::{w, HSTRING};
        use windows::Win32::UI::Shell::{
            ShellExecuteExW, SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW,
        };
        let file = HSTRING::from(p.as_os_str());
        let mut info = SHELLEXECUTEINFOW {
            cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_INVOKEIDLIST,
            lpVerb: w!("properties"),
            lpFile: windows::core::PCWSTR(file.as_ptr()),
            nShow: 5,
            ..Default::default()
        };
        // SAFETY: the struct and its strings live for the call.
        unsafe {
            let _ = ShellExecuteExW(&mut info);
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum FileOp {
    Copy,
    Move,
    Delete,
}

/// Copy, move or delete (to the Recycle Bin) through Windows' own file
/// operation: its progress window, conflicts, undo.
fn file_op(op: FileOp, from: &[PathBuf], to: Option<&Path>) {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{
            SHFileOperationW, FOF_ALLOWUNDO, FO_COPY, FO_DELETE, FO_MOVE, SHFILEOPSTRUCTW,
        };
        // Double-NUL-terminated lists.
        let list = |ps: &[PathBuf]| -> Vec<u16> {
            let mut v = Vec::new();
            for p in ps {
                v.extend(p.as_os_str().to_string_lossy().encode_utf16());
                v.push(0);
            }
            v.push(0);
            v
        };
        let src = list(from);
        let dst = to.map(|t| list(&[t.to_path_buf()]));
        let mut s = SHFILEOPSTRUCTW {
            wFunc: match op {
                FileOp::Copy => FO_COPY,
                FileOp::Move => FO_MOVE,
                FileOp::Delete => FO_DELETE,
            },
            pFrom: windows::core::PCWSTR(src.as_ptr()),
            pTo: dst.as_ref().map_or(windows::core::PCWSTR::null(), |d| {
                windows::core::PCWSTR(d.as_ptr())
            }),
            fFlags: FOF_ALLOWUNDO.0 as u16,
            ..Default::default()
        };
        // SAFETY: the lists live for the call.
        unsafe {
            let _ = SHFileOperationW(&mut s);
        }
    }
}

/// The clipboard of files, inside the app (and as text for others).
#[derive(Default)]
struct Clip {
    paths: Vec<PathBuf>,
    cut: bool,
}

struct App {
    tabs: Vec<Tab>,
    active: usize,
    sort: Sort,
    ascending: bool,
    view: View,
    show_hidden: bool,
    clip: Clip,
    menu: Option<(egui::Pos2, Option<PathBuf>)>,
    thumbs: std::collections::HashMap<PathBuf, Option<egui::TextureHandle>>,
    thumb_queue: ThumbQueue,
    thumb_asked: std::collections::HashSet<PathBuf>,
    last_click: Option<(PathBuf, Instant)>,
    places: Vec<(&'static str, PathBuf)>,
}

impl App {
    fn new(cc: &eframe::CreationContext, start: Option<PathBuf>) -> Self {
        cc.egui_ctx
            .set_fonts(tzt_rig::fonts::app_font_definitions());
        tzt_rig::theme::DialogColors::dark().apply_to_ctx(&cc.egui_ctx);
        let home = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_default();
        let places = vec![
            ("Desktop", home.join("Desktop")),
            ("Downloads", home.join("Downloads")),
            ("Documents", home.join("Documents")),
            ("Pictures", home.join("Pictures")),
            ("Videos", home.join("Videos")),
            ("Music", home.join("Music")),
        ];
        Self {
            tabs: vec![Tab::new(start, &cc.egui_ctx)],
            active: 0,
            sort: Sort::Name,
            ascending: true,
            view: View::Details,
            show_hidden: false,
            clip: Clip::default(),
            menu: None,
            thumbs: Default::default(),
            thumb_queue: Default::default(),
            thumb_asked: Default::default(),
            last_click: None,
            places,
        }
    }

    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    /// The entries shown: filtered, without hidden ones unless asked, sorted
    /// with folders first.
    fn shown(&self) -> Vec<Entry> {
        let t = &self.tabs[self.active];
        let mut v = if let Some(s) = &t.search {
            s.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0
                .clone()
        } else {
            t.listing
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .entries
                .clone()
                .unwrap_or_default()
        };
        let f = t.filter.to_lowercase();
        v.retain(|e| {
            (self.show_hidden || !e.hidden)
                && (t.search.is_some() || f.is_empty() || e.name.to_lowercase().contains(&f))
        });
        let asc = self.ascending;
        let sort = self.sort;
        v.sort_by(|a, b| {
            b.dir.cmp(&a.dir).then_with(|| {
                let o = match sort {
                    Sort::Name => natural(&a.name, &b.name),
                    Sort::Modified => a.modified.cmp(&b.modified),
                    Sort::Kind => a.kind.cmp(&b.kind),
                    Sort::Size => a.size.cmp(&b.size),
                };
                if asc {
                    o
                } else {
                    o.reverse()
                }
            })
        });
        v
    }

    fn open_entry(&mut self, e: &Entry, ctx: &egui::Context) {
        if e.dir {
            self.tab().go(Some(e.path.clone()), ctx);
        } else {
            shell_open(&e.path);
        }
    }

    fn paste(&mut self, ctx: &egui::Context) {
        let Some(dst) = self.tabs[self.active].path.clone() else {
            return;
        };
        if self.clip.paths.is_empty() {
            return;
        }
        let paths = self.clip.paths.clone();
        let op = if self.clip.cut {
            FileOp::Move
        } else {
            FileOp::Copy
        };
        if self.clip.cut {
            self.clip = Clip::default();
        }
        let ctx2 = ctx.clone();
        std::thread::spawn(move || {
            file_op(op, &paths, Some(&dst));
            ctx2.request_repaint();
        });
        self.after_op(ctx);
    }

    fn delete_selected(&mut self, ctx: &egui::Context) {
        let sel = self.tabs[self.active].selected.clone();
        if sel.is_empty() {
            return;
        }
        std::thread::spawn(move || file_op(FileOp::Delete, &sel, None));
        self.after_op(ctx);
    }

    /// Reads the folder again a moment after an operation.
    fn after_op(&mut self, ctx: &egui::Context) {
        let listing = Arc::clone(&self.tabs[self.active].listing);
        let path = self.tabs[self.active].path.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for wait in [600u64, 2000, 5000] {
                std::thread::sleep(Duration::from_millis(wait));
                if let Some(p) = &path {
                    if let Ok(v) = read_dir(p) {
                        listing
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .entries = Some(v);
                        ctx.request_repaint();
                    }
                }
            }
        });
    }

    fn start_search(&mut self, ctx: &egui::Context) {
        let t = &mut self.tabs[self.active];
        let (Some(root), q) = (t.path.clone(), t.filter.to_lowercase()) else {
            return;
        };
        if q.len() < 2 {
            t.search = None;
            return;
        }
        let out = Arc::new(Mutex::new((Vec::new(), false)));
        t.search = Some(Arc::clone(&out));
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut stack = vec![root];
            let mut found = 0usize;
            let start = Instant::now();
            while let Some(dir) = stack.pop() {
                // A newer search replaced this one.
                if Arc::strong_count(&out) == 1 || start.elapsed() > Duration::from_secs(60) {
                    break;
                }
                let Ok(list) = read_dir(&dir) else { continue };
                let mut hits = Vec::new();
                for e in list {
                    if e.dir {
                        stack.push(e.path.clone());
                    }
                    if e.name.to_lowercase().contains(&q) {
                        hits.push(e);
                    }
                }
                if !hits.is_empty() {
                    found += hits.len();
                    out.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .0
                        .extend(hits);
                    ctx.request_repaint();
                }
                if found > 5000 {
                    break;
                }
            }
            out.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .1 = true;
            ctx.request_repaint();
        });
    }

    fn thumb(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
        if let Some(t) = self.thumbs.get(path) {
            return t.clone();
        }
        if self.thumb_asked.insert(path.to_path_buf()) {
            let q = Arc::clone(&self.thumb_queue);
            let p = path.to_path_buf();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let px = tzt_rig::gallery::thumbnail(&p, 192);
                q.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push((p, px));
                ctx.request_repaint();
            });
        }
        None
    }
}

/// Names with numbers in them sort as people expect (2 before 10).
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let o = n
                    .trim_start_matches('0')
                    .len()
                    .cmp(&m.trim_start_matches('0').len())
                    .then_with(|| n.trim_start_matches('0').cmp(m.trim_start_matches('0')));
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != std::cmp::Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// A simple line icon for a folder, drive or file, in `r`.
fn paint_icon(p: &egui::Painter, r: egui::Rect, e: &Entry) {
    let c = r.center();
    let s = r.width().min(r.height());
    if e.kind == "Drive" {
        let body = egui::Rect::from_center_size(c, egui::vec2(s * 0.9, s * 0.5));
        p.rect_filled(body, s * 0.12, egui::Color32::from_rgb(88, 94, 110));
        p.circle_filled(
            egui::pos2(body.right() - s * 0.18, body.center().y),
            s * 0.06,
            egui::Color32::from_rgb(120, 220, 140),
        );
    } else if e.dir {
        let back = egui::Rect::from_center_size(
            c + egui::vec2(0.0, s * 0.04),
            egui::vec2(s * 0.92, s * 0.66),
        );
        p.rect_filled(back, s * 0.1, egui::Color32::from_rgb(214, 170, 72));
        let tab = egui::Rect::from_min_size(
            back.min - egui::vec2(0.0, s * 0.1),
            egui::vec2(s * 0.38, s * 0.18),
        );
        p.rect_filled(tab, s * 0.06, egui::Color32::from_rgb(214, 170, 72));
        let front = egui::Rect::from_min_max(back.min + egui::vec2(0.0, s * 0.12), back.max);
        p.rect_filled(front, s * 0.1, egui::Color32::from_rgb(238, 196, 96));
    } else {
        let page = egui::Rect::from_center_size(c, egui::vec2(s * 0.68, s * 0.86));
        p.rect_filled(page, s * 0.08, egui::Color32::from_rgb(70, 75, 88));
        let ext = e
            .path
            .extension()
            .map(|x| x.to_string_lossy().to_uppercase())
            .unwrap_or_default();
        let ext: String = ext.chars().take(4).collect();
        p.text(
            page.center(),
            egui::Align2::CENTER_CENTER,
            ext,
            egui::FontId::proportional((s * 0.2).max(7.0)),
            TEXT,
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        // Thumbnails that came in.
        let came: Vec<_> = std::mem::take(
            &mut *self
                .thumb_queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        for (p, px) in came {
            let tex = px.map(|(rgba, w, h)| {
                ctx.load_texture(
                    p.to_string_lossy(),
                    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba),
                    egui::TextureOptions::LINEAR,
                )
            });
            self.thumbs.insert(p, tex);
        }
        let shown = self.shown();
        self.keys(ctx, &shown);

        // ── Sidebar ─────────────────────────────────────────────
        egui::Panel::left("places")
            .exact_size(210.0)
            .resizable(false)
            .frame(
                egui::Frame::NONE
                    .fill(SIDE)
                    .inner_margin(egui::Margin::symmetric(10, 12)),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                let mut go: Option<Option<PathBuf>> = None;
                section(ui, "Places");
                for (name, path) in &self.places {
                    let on = self.tabs[self.active].path.as_deref() == Some(path.as_path());
                    if nav(ui, name, on).clicked() {
                        go = Some(Some(path.clone()));
                    }
                }
                ui.add_space(10.0);
                section(ui, "This PC");
                if nav(ui, "This PC", self.tabs[self.active].path.is_none()).clicked() {
                    go = Some(None);
                }
                for d in drives() {
                    let on = self.tabs[self.active].path.as_deref() == Some(d.path.as_path());
                    let r = nav(ui, &d.name, on);
                    if let Some((free, total)) = space(&d.path) {
                        let bar = egui::Rect::from_min_size(
                            egui::pos2(r.rect.left() + 12.0, r.rect.bottom() - 5.0),
                            egui::vec2(r.rect.width() - 24.0, 3.0),
                        );
                        ui.painter().rect_filled(bar, 1.5, LINE);
                        let used = 1.0 - free as f32 / total.max(1) as f32;
                        let fill =
                            egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * used, 3.0));
                        ui.painter().rect_filled(
                            fill,
                            1.5,
                            if used > 0.9 {
                                egui::Color32::from_rgb(255, 99, 88)
                            } else {
                                ACCENT
                            },
                        );
                    }
                    if r.clicked() {
                        go = Some(Some(d.path.clone()));
                    }
                }
                if let Some(p) = go {
                    self.tab().go(p, ctx);
                }
            });

        // ── Top: tabs, then the path bar ───────────────────────
        egui::Panel::top("bar")
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mut close = None;
                    for i in 0..self.tabs.len() {
                        let on = i == self.active;
                        let title: String = self.tabs[i].title().chars().take(24).collect();
                        let r = ui.add(
                            egui::Button::new(egui::RichText::new(title).color(if on {
                                TEXT
                            } else {
                                SUB
                            }))
                            .fill(if on {
                                ROW_SEL
                            } else {
                                egui::Color32::TRANSPARENT
                            })
                            .corner_radius(8),
                        );
                        if r.clicked() {
                            self.active = i;
                        }
                        if r.middle_clicked() && self.tabs.len() > 1 {
                            close = Some(i);
                        }
                    }
                    if ui
                        .add(egui::Button::new("+").corner_radius(8))
                        .on_hover_text("New tab (Ctrl+T)")
                        .clicked()
                    {
                        let p = self.tabs[self.active].path.clone();
                        self.tabs.push(Tab::new(p, ctx));
                        self.active = self.tabs.len() - 1;
                    }
                    if let Some(i) = close {
                        self.tabs.remove(i);
                        self.active = self.active.min(self.tabs.len() - 1);
                    }
                });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let t = &self.tabs[self.active];
                    let (can_back, can_fwd, up) = (
                        !t.back.is_empty(),
                        !t.forward.is_empty(),
                        t.path.as_ref().map(|p| p.parent().map(Path::to_path_buf)),
                    );
                    if ui
                        .add_enabled(can_back, egui::Button::new("←").corner_radius(8))
                        .clicked()
                    {
                        self.back(ctx);
                    }
                    if ui
                        .add_enabled(can_fwd, egui::Button::new("→").corner_radius(8))
                        .clicked()
                    {
                        self.forward(ctx);
                    }
                    if ui
                        .add_enabled(up.is_some(), egui::Button::new("↑").corner_radius(8))
                        .clicked()
                    {
                        if let Some(p) = up {
                            self.tab().go(p, ctx);
                        }
                    }
                    if ui.add(egui::Button::new("⟳").corner_radius(8)).clicked() {
                        self.tab().refresh(ctx);
                    }
                    // The path: segments to click, or text to type.
                    let search_w = 230.0;
                    let width = (ui.available_width() - search_w - 12.0).max(120.0);
                    let tab = &mut self.tabs[self.active];
                    if let Some(text) = &mut tab.editing_path {
                        let r = ui.add(egui::TextEdit::singleline(text).desired_width(width));
                        r.request_focus();
                        if r.lost_focus() {
                            let typed = PathBuf::from(text.trim());
                            tab.editing_path = None;
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) && typed.exists() {
                                if typed.is_dir() {
                                    tab.go(Some(typed), ctx);
                                } else {
                                    shell_open(&typed);
                                }
                            }
                        }
                    } else {
                        let frame = egui::Frame::NONE
                            .fill(SIDE)
                            .corner_radius(8)
                            .inner_margin(egui::Margin::symmetric(8, 4));
                        let resp = frame.show(ui, |ui| {
                            ui.set_width(width - 16.0);
                            ui.horizontal(|ui| {
                                let mut target = None;
                                if ui.link(egui::RichText::new("This PC").color(SUB)).clicked() {
                                    target = Some(None);
                                }
                                if let Some(p) = &tab.path {
                                    let mut acc = PathBuf::new();
                                    for comp in p.components() {
                                        acc.push(comp);
                                        let name = comp
                                            .as_os_str()
                                            .to_string_lossy()
                                            .trim_end_matches('\\')
                                            .to_string();
                                        if name.is_empty() {
                                            continue;
                                        }
                                        ui.label(egui::RichText::new("›").color(SUB));
                                        if ui.link(egui::RichText::new(name).color(TEXT)).clicked()
                                        {
                                            target = Some(Some(acc.clone()));
                                        }
                                    }
                                }
                                target
                            })
                            .inner
                        });
                        if let Some(target) = resp.inner {
                            tab.go(target, ctx);
                        } else if resp.response.interact(egui::Sense::click()).clicked() {
                            tab.editing_path = Some(
                                tab.path
                                    .as_ref()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .unwrap_or_default(),
                            );
                        }
                    }
                    let tab = &mut self.tabs[self.active];
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut tab.filter)
                            .hint_text("Search this folder")
                            .desired_width(search_w),
                    );
                    if r.changed() {
                        tab.search = None;
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        self.start_search(ctx);
                    }
                });
            });

        // ── Bottom: what is there, the view ─────────────────────
        egui::Panel::bottom("status")
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(12, 6)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let sel = self.tabs[self.active].selected.len();
                    let searching = self.tabs[self.active].search.as_ref().map(|s| {
                        !s.lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .1
                    });
                    let mut text = format!("{} items", shown.len());
                    if sel > 0 {
                        text += &format!("  ·  {sel} selected");
                    }
                    if searching == Some(true) {
                        text += "  ·  searching…";
                    }
                    ui.label(egui::RichText::new(text).size(12.0).color(SUB));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.checkbox(&mut self.show_hidden, "Hidden items");
                        if ui
                            .selectable_label(self.view == View::Icons, "Icons")
                            .clicked()
                        {
                            self.view = View::Icons;
                        }
                        if ui
                            .selectable_label(self.view == View::Details, "Details")
                            .clicked()
                        {
                            self.view = View::Details;
                        }
                    });
                });
            });

        // ── The folder ──────────────────────────────────────────
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                let loading = self.tabs[self.active]
                    .listing
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .entries
                    .is_none();
                if let Some(err) = self.tabs[self.active]
                    .listing
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .error
                    .clone()
                {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new(err).color(SUB)));
                    return;
                }
                if loading {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| ui.spinner());
                    return;
                }
                match self.view {
                    View::Details => self.details(ui, ctx, &shown),
                    View::Icons => self.icons(ui, ctx, &shown),
                }
                // A right-click on empty space.
                let rest = ui.interact(
                    ui.max_rect(),
                    ui.scope_id().with("bg"),
                    egui::Sense::click(),
                );
                if rest.secondary_clicked() {
                    self.menu = rest.interact_pointer_pos().map(|p| (p, None));
                } else if rest.clicked() {
                    self.tab().selected.clear();
                }
            });
        self.context_menu(ctx);
    }
}

fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(egui::RichText::new(text).size(11.0).strong().color(SUB));
    ui.add_space(2.0);
}

fn nav(ui: &mut egui::Ui, text: &str, on: bool) -> egui::Response {
    let (r, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::click());
    let fill = if on {
        ROW_SEL
    } else if resp.hovered() {
        ROW_HOVER
    } else {
        egui::Color32::TRANSPARENT
    };
    ui.painter().rect_filled(r, 7.0, fill);
    ui.painter().text(
        egui::pos2(r.left() + 12.0, r.center().y - 2.0),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.5),
        if on {
            TEXT
        } else {
            egui::Color32::from_gray(205)
        },
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl App {
    fn back(&mut self, ctx: &egui::Context) {
        let t = self.tab();
        if let Some(p) = t.back.pop() {
            let cur = t.path.clone();
            t.forward.push(cur);
            t.load(p, ctx);
        }
    }

    fn forward(&mut self, ctx: &egui::Context) {
        let t = self.tab();
        if let Some(p) = t.forward.pop() {
            let cur = t.path.clone();
            t.back.push(cur);
            t.load(p, ctx);
        }
    }

    fn click(
        &mut self,
        i: usize,
        e: &Entry,
        shown: &[Entry],
        ctx: &egui::Context,
        mods: egui::Modifiers,
    ) {
        // A second click on the same item soon after opens it.
        let double = self
            .last_click
            .as_ref()
            .is_some_and(|(p, t)| *p == e.path && t.elapsed() < Duration::from_millis(450));
        self.last_click = Some((e.path.clone(), Instant::now()));
        if double && !mods.ctrl && !mods.shift {
            self.last_click = None;
            self.open_entry(e, ctx);
            return;
        }
        let t = self.tab();
        if mods.ctrl {
            if let Some(pos) = t.selected.iter().position(|p| *p == e.path) {
                t.selected.remove(pos);
            } else {
                t.selected.push(e.path.clone());
            }
            t.anchor = Some(i);
        } else if mods.shift {
            let a = t.anchor.unwrap_or(i);
            let (lo, hi) = (a.min(i), a.max(i));
            t.selected = shown[lo..=hi].iter().map(|e| e.path.clone()).collect();
        } else {
            t.selected = vec![e.path.clone()];
            t.anchor = Some(i);
        }
    }

    fn details(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, shown: &[Entry]) {
        let w = ui.available_width();
        let cols = [w * 0.48, w * 0.2, w * 0.18, w * 0.14];
        // The header: click to sort.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (k, (label, sort)) in [
                ("Name", Sort::Name),
                ("Date modified", Sort::Modified),
                ("Type", Sort::Kind),
                ("Size", Sort::Size),
            ]
            .into_iter()
            .enumerate()
            {
                let mark = if self.sort == sort {
                    if self.ascending {
                        " ▲"
                    } else {
                        " ▼"
                    }
                } else {
                    ""
                };
                let (r, resp) =
                    ui.allocate_exact_size(egui::vec2(cols[k], 28.0), egui::Sense::click());
                ui.painter().text(
                    egui::pos2(r.left() + 10.0, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    format!("{label}{mark}"),
                    egui::FontId::proportional(12.0),
                    SUB,
                );
                if resp.clicked() {
                    if self.sort == sort {
                        self.ascending = !self.ascending;
                    } else {
                        self.sort = sort;
                        self.ascending = true;
                    }
                }
            }
        });
        let rh = 30.0;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, rh, shown.len(), |ui, range| {
                for i in range {
                    let e = &shown[i];
                    let (r, resp) =
                        ui.allocate_exact_size(egui::vec2(w, rh), egui::Sense::click_and_drag());
                    let sel = self.tabs[self.active].selected.contains(&e.path);
                    let fill = if sel {
                        ROW_SEL
                    } else if resp.hovered() {
                        ROW_HOVER
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(r, 6.0, fill);
                    let icon = egui::Rect::from_min_size(
                        egui::pos2(r.left() + 8.0, r.top() + 5.0),
                        egui::vec2(20.0, 20.0),
                    );
                    paint_icon(ui.painter(), icon, e);
                    let renaming = self.tabs[self.active]
                        .renaming
                        .as_ref()
                        .is_some_and(|(p, _)| *p == e.path);
                    if renaming {
                        let name_r = egui::Rect::from_min_size(
                            egui::pos2(r.left() + 36.0, r.top() + 3.0),
                            egui::vec2(cols[0] - 44.0, rh - 6.0),
                        );
                        let mut done = None;
                        if let Some((_, text)) = &mut self.tabs[self.active].renaming {
                            let te = ui.put(name_r, egui::TextEdit::singleline(text));
                            te.request_focus();
                            if te.lost_focus() {
                                done = Some((
                                    ui.input(|i| i.key_pressed(egui::Key::Enter)),
                                    text.clone(),
                                ));
                            }
                        }
                        if let Some((ok, name)) = done {
                            self.tabs[self.active].renaming = None;
                            if ok && !name.trim().is_empty() && name != e.name {
                                let to = e.path.with_file_name(name.trim());
                                let _ = std::fs::rename(&e.path, &to);
                                self.tab().refresh(ctx);
                            }
                        }
                    } else {
                        ui.painter().text(
                            egui::pos2(r.left() + 36.0, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            &e.name,
                            egui::FontId::proportional(13.0),
                            TEXT,
                        );
                    }
                    let mut x = r.left() + cols[0];
                    let date = e
                        .modified
                        .map(|t| {
                            chrono::DateTime::<chrono::Local>::from(t)
                                .format("%Y-%m-%d %H:%M")
                                .to_string()
                        })
                        .unwrap_or_default();
                    for (k, text) in [
                        (1, date),
                        (2, e.kind.clone()),
                        (3, if e.dir { String::new() } else { human(e.size) }),
                    ] {
                        ui.painter().text(
                            egui::pos2(x + 10.0, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            text,
                            egui::FontId::proportional(12.0),
                            SUB,
                        );
                        x += cols[k];
                    }
                    if resp.clicked() {
                        let mods = ui.input(|i| i.modifiers);
                        self.click(i, e, shown, ctx, mods);
                    }
                    if resp.secondary_clicked() {
                        if !sel {
                            self.tab().selected = vec![e.path.clone()];
                        }
                        self.menu = resp
                            .interact_pointer_pos()
                            .map(|p| (p, Some(e.path.clone())));
                    }
                }
            });
    }

    fn icons(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, shown: &[Entry]) {
        let cell = egui::vec2(132.0, 140.0);
        let per = ((ui.available_width() / cell.x).floor() as usize).max(1);
        let rows = shown.len().div_ceil(per);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, cell.y, rows, |ui, range| {
                for row in range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for i in row * per..((row + 1) * per).min(shown.len()) {
                            let e = &shown[i];
                            let (r, resp) = ui.allocate_exact_size(cell, egui::Sense::click());
                            let sel = self.tabs[self.active].selected.contains(&e.path);
                            let fill = if sel {
                                ROW_SEL
                            } else if resp.hovered() {
                                ROW_HOVER
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            let inner = r.shrink(4.0);
                            ui.painter().rect_filled(inner, 10.0, fill);
                            let pic = egui::Rect::from_min_size(
                                inner.min + egui::vec2(12.0, 8.0),
                                egui::vec2(inner.width() - 24.0, 88.0),
                            );
                            let media = !e.dir
                                && matches!(
                                    e.path
                                        .extension()
                                        .map(|x| x.to_string_lossy().to_lowercase())
                                        .as_deref(),
                                    Some(
                                        "png"
                                            | "jpg"
                                            | "jpeg"
                                            | "gif"
                                            | "bmp"
                                            | "webp"
                                            | "mp4"
                                            | "mkv"
                                            | "mov"
                                    )
                                );
                            let tex = if media {
                                self.thumb(ctx, &e.path)
                            } else {
                                None
                            };
                            if let Some(t) = tex {
                                let sz = t.size_vec2();
                                let k = (pic.width() / sz.x).min(pic.height() / sz.y);
                                egui::Image::new(&t).corner_radius(6).paint_at(
                                    ui,
                                    egui::Rect::from_center_size(pic.center(), sz * k),
                                );
                            } else {
                                paint_icon(
                                    ui.painter(),
                                    egui::Rect::from_center_size(
                                        pic.center(),
                                        egui::vec2(64.0, 64.0),
                                    ),
                                    e,
                                );
                            }
                            let name = egui::Rect::from_min_max(
                                egui::pos2(inner.left() + 6.0, pic.bottom() + 6.0),
                                inner.max - egui::vec2(6.0, 4.0),
                            );
                            let mut job = egui::text::LayoutJob::simple(
                                e.name.clone(),
                                egui::FontId::proportional(12.0),
                                TEXT,
                                name.width(),
                            );
                            job.wrap.max_rows = 2;
                            job.halign = egui::Align::Center;
                            let g = ui.painter().layout_job(job);
                            ui.painter()
                                .galley(egui::pos2(name.center().x, name.top()), g, TEXT);
                            if resp.clicked() {
                                let mods = ui.input(|i| i.modifiers);
                                self.click(i, e, shown, ctx, mods);
                            }
                            if resp.secondary_clicked() {
                                if !sel {
                                    self.tab().selected = vec![e.path.clone()];
                                }
                                self.menu = resp
                                    .interact_pointer_pos()
                                    .map(|p| (p, Some(e.path.clone())));
                            }
                        }
                    });
                }
            });
    }

    fn context_menu(&mut self, ctx: &egui::Context) {
        let Some((pos, on)) = self.menu.clone() else {
            return;
        };
        let mut close = false;
        let area = egui::Area::new(egui::Id::unique("files-menu"))
            .fixed_pos(pos)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(SIDE)
                    .corner_radius(10)
                    .show(ui, |ui| {
                        ui.set_min_width(190.0);
                        let item = |ui: &mut egui::Ui, text: &str, enabled: bool| {
                            ui.add_enabled(
                                enabled,
                                egui::Button::new(text)
                                    .frame(false)
                                    .min_size(egui::vec2(180.0, 26.0)),
                            )
                            .clicked()
                        };
                        let has = on.is_some();
                        if has && item(ui, "Open", true) {
                            if let Some(p) = &on {
                                if p.is_dir() {
                                    self.tab().go(Some(p.clone()), ctx);
                                } else {
                                    shell_open(p);
                                }
                            }
                            close = true;
                        }
                        if has
                            && item(
                                ui,
                                "Open in a new tab",
                                on.as_ref().is_some_and(|p| p.is_dir()),
                            )
                        {
                            if let Some(p) = &on {
                                self.tabs.push(Tab::new(Some(p.clone()), ctx));
                                self.active = self.tabs.len() - 1;
                            }
                            close = true;
                        }
                        if has && item(ui, "Cut", true) {
                            self.clip = Clip {
                                paths: self.tabs[self.active].selected.clone(),
                                cut: true,
                            };
                            close = true;
                        }
                        if has && item(ui, "Copy", true) {
                            self.clip = Clip {
                                paths: self.tabs[self.active].selected.clone(),
                                cut: false,
                            };
                            close = true;
                        }
                        if item(
                            ui,
                            "Paste",
                            !self.clip.paths.is_empty() && self.tabs[self.active].path.is_some(),
                        ) {
                            self.paste(ctx);
                            close = true;
                        }
                        if has && item(ui, "Copy the path", true) {
                            let text = self.tabs[self.active]
                                .selected
                                .iter()
                                .map(|p| p.to_string_lossy().to_string())
                                .collect::<Vec<_>>()
                                .join("\r\n");
                            ctx.copy_text(text);
                            close = true;
                        }
                        if has && item(ui, "Rename", self.tabs[self.active].selected.len() == 1) {
                            if let Some(p) = &on {
                                let name = p
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                self.tab().renaming = Some((p.clone(), name));
                                self.view = View::Details;
                            }
                            close = true;
                        }
                        if has && item(ui, "Delete", true) {
                            self.delete_selected(ctx);
                            close = true;
                        }
                        ui.separator();
                        if item(ui, "New folder", self.tabs[self.active].path.is_some()) {
                            if let Some(dir) = self.tabs[self.active].path.clone() {
                                let mut n = 1;
                                let mut target = dir.join("New folder");
                                while target.exists() {
                                    n += 1;
                                    target = dir.join(format!("New folder ({n})"));
                                }
                                if std::fs::create_dir(&target).is_ok() {
                                    let name = target
                                        .file_name()
                                        .map(|x| x.to_string_lossy().to_string())
                                        .unwrap_or_default();
                                    self.tab().refresh(ctx);
                                    self.tab().renaming = Some((target.clone(), name));
                                    self.tab().selected = vec![target];
                                    self.view = View::Details;
                                }
                            }
                            close = true;
                        }
                        if item(ui, "Properties", true) {
                            let p = on.clone().or_else(|| self.tabs[self.active].path.clone());
                            if let Some(p) = p {
                                shell_properties(&p);
                            }
                            close = true;
                        }
                    });
            });
        let clicked_out = ctx.input(|i| i.pointer.any_click())
            && !area
                .response
                .rect
                .contains(ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default());
        if close || clicked_out || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.menu = None;
        }
    }

    fn keys(&mut self, ctx: &egui::Context, shown: &[Entry]) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (
            enter,
            back,
            del,
            f2,
            f5,
            ctrl_c,
            ctrl_x,
            ctrl_v,
            ctrl_a,
            ctrl_t,
            ctrl_w,
            alt_left,
            alt_right,
        ) = ctx.input(|i| {
            let m = i.modifiers;
            (
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Backspace),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::F2),
                i.key_pressed(egui::Key::F5),
                m.ctrl && i.key_pressed(egui::Key::C),
                m.ctrl && i.key_pressed(egui::Key::X),
                m.ctrl && i.key_pressed(egui::Key::V),
                m.ctrl && i.key_pressed(egui::Key::A),
                m.ctrl && i.key_pressed(egui::Key::T),
                m.ctrl && i.key_pressed(egui::Key::W),
                m.alt && i.key_pressed(egui::Key::ArrowLeft),
                m.alt && i.key_pressed(egui::Key::ArrowRight),
            )
        });
        let sel = self.tabs[self.active].selected.clone();
        if enter && sel.len() == 1 {
            if let Some(e) = shown.iter().find(|e| e.path == sel[0]).cloned() {
                self.open_entry(&e, ctx);
            }
        }
        if back || alt_left {
            self.back(ctx);
        }
        if alt_right {
            self.forward(ctx);
        }
        if del {
            self.delete_selected(ctx);
        }
        if f2 && sel.len() == 1 {
            let name = sel[0]
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            self.tab().renaming = Some((sel[0].clone(), name));
            self.view = View::Details;
        }
        if f5 {
            self.tab().refresh(ctx);
        }
        if ctrl_c && !sel.is_empty() {
            self.clip = Clip {
                paths: sel.clone(),
                cut: false,
            };
        }
        if ctrl_x && !sel.is_empty() {
            self.clip = Clip {
                paths: sel,
                cut: true,
            };
        }
        if ctrl_v {
            self.paste(ctx);
        }
        if ctrl_a {
            self.tab().selected = shown.iter().map(|e| e.path.clone()).collect();
        }
        if ctrl_t {
            let p = self.tabs[self.active].path.clone();
            self.tabs.push(Tab::new(p, ctx));
            self.active = self.tabs.len() - 1;
        }
        if ctrl_w && self.tabs.len() > 1 {
            self.tabs.remove(self.active);
            self.active = self.active.min(self.tabs.len() - 1);
        }
    }
}

fn main() -> eframe::Result<()> {
    // A folder from Windows (`"%1"`), or nothing for This PC. Windows can
    // also pass a shell name ("::{…}") for This PC.
    let start = std::env::args()
        .nth(1)
        .map(|a| a.trim_matches('"').to_string())
        .filter(|a| !a.starts_with("::") && !a.is_empty())
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VANTA Files")
            .with_inner_size([1100.0, 700.0])
            .with_min_inner_size([640.0, 400.0])
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../../../assets/icon-256.png"))
                    .unwrap_or_default(),
            ),
        ..Default::default()
    };
    eframe::run_native(
        "VANTA Files",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, start)))),
    )
}

#[cfg(test)]
mod tests {
    use super::natural;
    use std::cmp::Ordering;

    #[test]
    fn numbers_sort_by_value() {
        assert_eq!(natural("file2", "file10"), Ordering::Less);
        assert_eq!(natural("a", "B"), Ordering::Less);
        assert_eq!(natural("x10", "x10"), Ordering::Equal);
    }
}
