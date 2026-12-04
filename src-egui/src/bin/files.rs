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

// File Explorer's colours in dark mode (measured on Windows 11).
const STRIP: egui::Color32 = egui::Color32::from_rgb(32, 32, 32);
const HEAD: egui::Color32 = egui::Color32::from_rgb(44, 44, 44);
const FIELD: egui::Color32 = egui::Color32::from_rgb(56, 56, 56);
const BG: egui::Color32 = egui::Color32::from_rgb(25, 25, 25);
const SEP: egui::Color32 = egui::Color32::from_rgb(58, 58, 58);
const MENU: egui::Color32 = egui::Color32::from_rgb(44, 44, 44);
const HOVER: egui::Color32 = egui::Color32::from_rgb(45, 45, 45);
const PRESSED: egui::Color32 = egui::Color32::from_rgb(40, 40, 40);
const SELECTED: egui::Color32 = egui::Color32::from_rgb(65, 65, 65);
const SELECTED_HOVER: egui::Color32 = egui::Color32::from_rgb(75, 75, 75);
const TEXT: egui::Color32 = egui::Color32::from_rgb(255, 255, 255);
const SUB: egui::Color32 = egui::Color32::from_rgb(200, 200, 200);
const DIM: egui::Color32 = egui::Color32::from_rgb(110, 110, 110);
const BLUE: egui::Color32 = egui::Color32::from_rgb(96, 205, 255);

use tzt_rig::files_look::{glyph, t};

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

    #[allow(dead_code)]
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
#[allow(dead_code)]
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
#[allow(dead_code)]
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
    /// Windows' icons, type names and folder names, remembered.
    icons: std::collections::HashMap<String, Option<egui::TextureHandle>>,
    types: std::collections::HashMap<String, String>,
    names: std::collections::HashMap<PathBuf, String>,
    /// The open drop-down of the command bar, under its button.
    drop: Option<(Drop, egui::Rect)>,
    /// This PC unfolded in the navigation pane.
    pc_open: bool,
    hwnd: isize,
    title_sent: Option<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext, start: Option<PathBuf>) -> Self {
        cc.egui_ctx.set_fonts(tzt_rig::files_look::fonts());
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
            icons: Default::default(),
            types: Default::default(),
            names: Default::default(),
            drop: None,
            pc_open: true,
            hwnd: 0,
            title_sent: None,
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
impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        egui::Rgba::from(BG).to_array()
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        #[cfg(windows)]
        if self.hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.hwnd = w.hwnd.get();
                    tzt_rig::files_look::round_corners(self.hwnd);
                }
            }
        }
        let _ = frame;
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
        // The taskbar shows the folder's name, as for File Explorer.
        let title = self.tab_title(self.active);
        if self.title_sent.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title_sent = Some(title);
        }
        let shown = self.shown();
        self.keys(ctx, &shown);
        let f = Flow {
            rtl: tzt_rig::files_look::arabic(),
        };

        // ── Top: the tab strip, the address row, the command bar ────────
        egui::Panel::top("chrome")
            .exact_size(32.0 + 48.0 + 48.0)
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let full = ui.max_rect();
                let strip = egui::Rect::from_min_size(full.min, egui::vec2(full.width(), 32.0));
                let row = egui::Rect::from_min_size(
                    full.min + egui::vec2(0.0, 32.0),
                    egui::vec2(full.width(), 48.0),
                );
                let bar = egui::Rect::from_min_size(
                    full.min + egui::vec2(0.0, 80.0),
                    egui::vec2(full.width(), 48.0),
                );
                self.strip(ui, ctx, strip, f);
                self.address_row(ui, ctx, row, f);
                self.command_bar(ui, ctx, bar, f);
            });

        // ── Bottom: what is there, the views ────────────────────────────
        egui::Panel::bottom("status")
            .exact_size(26.0)
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let r = ui.max_rect();
                self.status_bar(ui, r, f, &shown);
            });

        // ── The navigation pane, at the reading start ───────────────────
        let side = if f.rtl {
            egui::Panel::right("places")
        } else {
            egui::Panel::left("places")
        };
        side.default_size(220.0)
            .size_range(150.0..=420.0)
            .resizable(true)
            .show_separator_line(false)
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                // The divider at its inner edge.
                let r = ui.max_rect();
                let x = if f.rtl {
                    r.left() + 0.5
                } else {
                    r.right() - 0.5
                };
                ui.painter().line_segment(
                    [egui::pos2(x, r.top()), egui::pos2(x, r.bottom())],
                    egui::Stroke::new(1.0, egui::Color32::from_gray(43)),
                );
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        self.nav_pane(ui, ctx, f);
                    });
            });

        // ── The folder ──────────────────────────────────────────────────
        egui::CentralPanel::default()
            .frame(
                egui::Frame::NONE
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(4, 0)),
            )
            .show(ui, |ui| {
                let (loading, err) = {
                    let l = self.tabs[self.active]
                        .listing
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    (l.entries.is_none(), l.error.clone())
                };
                if let Some(err) = err {
                    ui.add_space(30.0);
                    ui.vertical_centered(|ui| ui.label(egui::RichText::new(err).color(SUB)));
                    return;
                }
                if loading {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| ui.spinner());
                    return;
                }
                if shown.is_empty() {
                    ui.add_space(24.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new(t("This folder is empty.", "هذا المجلد فارغ."))
                                .size(13.0)
                                .color(SUB),
                        )
                    });
                }
                match self.view {
                    View::Details => self.details(ui, ctx, &shown, f),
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
        self.edges(ctx);
        self.drop_menu(ctx, f);
        self.context_menu(ctx, f);
    }
}

impl App {
    /// Without Windows' frame the edges resize the window by hand.
    fn edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        let r = ctx.content_rect();
        let k = 5.0;
        let (l, rr, t0, b) = (
            pos.x - r.left() < k,
            r.right() - pos.x < k,
            pos.y - r.top() < k,
            r.bottom() - pos.y < k,
        );
        use egui::viewport::ResizeDirection as D;
        let dir = match (l, rr, t0, b) {
            (true, _, true, _) => Some(D::NorthWest),
            (_, true, true, _) => Some(D::NorthEast),
            (true, _, _, true) => Some(D::SouthWest),
            (_, true, _, true) => Some(D::SouthEast),
            (true, ..) => Some(D::West),
            (_, true, ..) => Some(D::East),
            (_, _, true, _) => Some(D::North),
            (.., true) => Some(D::South),
            _ => None,
        };
        let Some(dir) = dir else { return };
        let icon = match dir {
            D::West | D::East => egui::CursorIcon::ResizeHorizontal,
            D::North | D::South => egui::CursorIcon::ResizeVertical,
            D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
            _ => egui::CursorIcon::ResizeNeSw,
        };
        ctx.set_cursor_icon(icon);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }
}

/// Lays a row out from the reading start: the right edge in Arabic.
#[derive(Clone, Copy)]
struct Flow {
    rtl: bool,
}

impl Flow {
    /// A rect `w` wide at `off` from the start edge of `outer`.
    fn at(self, outer: egui::Rect, off: f32, w: f32) -> egui::Rect {
        if self.rtl {
            egui::Rect::from_min_max(
                egui::pos2(outer.right() - off - w, outer.top()),
                egui::pos2(outer.right() - off, outer.bottom()),
            )
        } else {
            egui::Rect::from_min_max(
                egui::pos2(outer.left() + off, outer.top()),
                egui::pos2(outer.left() + off + w, outer.bottom()),
            )
        }
    }

    /// A rect `w` wide at `off` from the end edge of `outer`.
    fn at_end(self, outer: egui::Rect, off: f32, w: f32) -> egui::Rect {
        Flow { rtl: !self.rtl }.at(outer, off, w)
    }

    /// Text anchored at the start side of a point.
    fn start_align(self) -> egui::Align2 {
        if self.rtl {
            egui::Align2::RIGHT_CENTER
        } else {
            egui::Align2::LEFT_CENTER
        }
    }

    /// The x of a point `off` from the start edge.
    fn x(self, outer: egui::Rect, off: f32) -> f32 {
        if self.rtl {
            outer.right() - off
        } else {
            outer.left() + off
        }
    }
}

fn glyph(p: &egui::Painter, c: egui::Pos2, g: char, size: f32, color: egui::Color32) {
    p.text(
        c,
        egui::Align2::CENTER_CENTER,
        g,
        tzt_rig::files_look::icons(size),
        color,
    );
}

/// A flat button the size of `r`: a fill on hover and while pressed.
fn flat(
    ui: &mut egui::Ui,
    r: egui::Rect,
    id: impl std::hash::Hash + std::fmt::Debug,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let resp = ui.interact(r, ui.scope_id().with(id), sense);
    if enabled && (resp.hovered() || resp.is_pointer_button_down_on()) {
        let fill = if resp.is_pointer_button_down_on() {
            PRESSED
        } else {
            HOVER
        };
        ui.painter().rect_filled(r, 4.0, fill);
    }
    resp
}

/// The width of a text in a font.
fn text_w(ui: &egui::Ui, text: &str, font: egui::FontId) -> f32 {
    ui.painter()
        .layout_no_wrap(text.to_owned(), font, TEXT)
        .size()
        .x
}

/// Which drop-down of the command bar is open.
#[derive(Clone, Copy, PartialEq)]
enum Drop {
    New,
    Sort,
    View,
    More,
}

impl App {
    /// The tab strip: tabs, a new-tab button and the window's own buttons.
    fn strip(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: egui::Rect, f: Flow) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0.0, STRIP);
        // The window's buttons, at the end edge.
        let maxed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let btns = [
            (glyph::CLOSE, 0u8),
            (
                if maxed {
                    glyph::RESTORE
                } else {
                    glyph::MAXIMIZE
                },
                1,
            ),
            (glyph::MINIMIZE, 2),
        ];
        for (k, (g, what)) in btns.into_iter().enumerate() {
            let br = f.at_end(r, k as f32 * 46.0, 46.0);
            let resp = ui.interact(br, ui.scope_id().with(("win", what)), egui::Sense::click());
            if resp.hovered() {
                p.rect_filled(
                    br,
                    0.0,
                    if what == 0 {
                        egui::Color32::from_rgb(196, 43, 28)
                    } else {
                        HOVER
                    },
                );
            }
            glyph(&p, br.center(), g, 10.0, TEXT);
            if resp.clicked() {
                match what {
                    0 => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                    1 => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maxed)),
                    _ => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                }
            }
        }
        // The tabs.
        let room = r.width() - 3.0 * 46.0 - 60.0;
        let n = self.tabs.len().max(1) as f32;
        let tab_w = (room / n).clamp(80.0, 240.0);
        let mut off = 8.0;
        let mut close = None;
        let font = egui::FontId::proportional(12.0);
        for i in 0..self.tabs.len() {
            let tr = f.at(r, off, tab_w);
            let tr = egui::Rect::from_min_max(egui::pos2(tr.left(), r.top() + 4.0), tr.max);
            let on = i == self.active;
            let resp = ui.interact(tr, ui.scope_id().with(("tab", i)), egui::Sense::click());
            if on {
                p.rect_filled(
                    tr,
                    egui::CornerRadius {
                        nw: 8,
                        ne: 8,
                        sw: 0,
                        se: 0,
                    },
                    HEAD,
                );
            } else if resp.hovered() {
                p.rect_filled(
                    tr.shrink2(egui::vec2(0.0, 2.0)),
                    6.0,
                    egui::Color32::from_gray(40),
                );
            } else if i + 1 != self.active && i + 1 < self.tabs.len() {
                // A hairline between two tabs that are not chosen.
                let x = f.x(r, off + tab_w);
                p.line_segment(
                    [
                        egui::pos2(x, tr.top() + 8.0),
                        egui::pos2(x, tr.bottom() - 6.0),
                    ],
                    egui::Stroke::new(1.0, egui::Color32::from_gray(60)),
                );
            }
            // Icon, title, close.
            let icon_r = egui::Rect::from_center_size(
                egui::pos2(f.x(tr, 12.0 + 8.0), tr.center().y),
                egui::vec2(16.0, 16.0),
            );
            let key = self.tabs[i].path.clone();
            match &key {
                Some(path) => {
                    if let Some(tex) = self.icon_for(ctx, path, true) {
                        egui::Image::new(&tex).paint_at(ui, icon_r);
                    }
                }
                None => glyph(&p, icon_r.center(), glyph::PC, 14.0, TEXT),
            }
            let title = self.tab_title(i);
            let text_room = tab_w - 12.0 - 16.0 - 8.0 - 32.0;
            let g = p.layout(title, font.clone(), TEXT, text_room.max(10.0));
            let g = if g.rows.len() > 1 {
                p.layout_no_wrap(
                    self.tab_title(i).chars().take(28).collect::<String>() + "…",
                    font.clone(),
                    TEXT,
                )
            } else {
                g
            };
            let tx = f.x(tr, 12.0 + 16.0 + 8.0);
            let gx = if f.rtl { tx - g.size().x } else { tx };
            p.with_clip_rect(tr.shrink2(egui::vec2(28.0, 0.0))).galley(
                egui::pos2(gx, tr.center().y - g.size().y / 2.0),
                g,
                TEXT,
            );
            let xr = egui::Rect::from_center_size(
                egui::pos2(f.x(tr, tab_w - 18.0), tr.center().y),
                egui::vec2(24.0, 24.0),
            );
            let xresp = flat(ui, xr, ("tab-x", i), true);
            glyph(&p, xr.center(), glyph::CLOSE, 9.0, TEXT);
            if xresp.clicked() || resp.middle_clicked() {
                close = Some(i);
            } else if resp.clicked() {
                self.active = i;
            }
            off += tab_w;
        }
        // New tab.
        let plus = f.at(r, off + 6.0, 36.0).shrink2(egui::vec2(0.0, 4.0));
        let plus = egui::Rect::from_center_size(
            plus.center() + egui::vec2(0.0, 2.0),
            egui::vec2(36.0, 28.0),
        );
        if flat(ui, plus, "tab-new", true).clicked() {
            let p0 = self.tabs[self.active].path.clone();
            self.tabs.push(Tab::new(p0, ctx));
            self.active = self.tabs.len() - 1;
        }
        glyph(&p, plus.center(), glyph::ADD, 12.0, TEXT);
        if let Some(i) = close {
            if self.tabs.len() == 1 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.tabs.remove(i);
                if self.active >= i && self.active > 0 {
                    self.active -= 1;
                }
                self.active = self.active.min(self.tabs.len() - 1);
            }
        }
        // The empty strip moves the window; a double click maximizes it.
        let empty_start = off + 6.0 + 40.0;
        let drag_r = f.at(
            r,
            empty_start,
            (r.width() - empty_start - 3.0 * 46.0).max(0.0),
        );
        let drag = ui.interact(
            drag_r,
            ui.scope_id().with("drag"),
            egui::Sense::click_and_drag(),
        );
        if drag.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maxed));
        } else if drag.drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
    }

    /// Back, forward, up, refresh, the address and the search box.
    fn address_row(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: egui::Rect, f: Flow) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0.0, HEAD);
        let t = &self.tabs[self.active];
        let can_back = !t.back.is_empty();
        let can_fwd = !t.forward.is_empty();
        let up = t.path.as_ref().map(|p| p.parent().map(Path::to_path_buf));
        let (g_back, g_fwd) = if f.rtl {
            (glyph::FORWARD, glyph::BACK)
        } else {
            (glyph::BACK, glyph::FORWARD)
        };
        let mut off = 8.0;
        for (k, g, on) in [
            (0u8, g_back, can_back),
            (1, g_fwd, can_fwd),
            (2, glyph::UP, up.is_some()),
            (3, glyph::REFRESH, true),
        ] {
            let br =
                egui::Rect::from_center_size(f.at(r, off, 40.0).center(), egui::vec2(40.0, 36.0));
            let resp = flat(ui, br, ("nav", k), on);
            glyph(&p, br.center(), g, 15.0, if on { TEXT } else { DIM });
            if resp.clicked() {
                match k {
                    0 => self.back(ctx),
                    1 => self.forward(ctx),
                    2 => {
                        if let Some(Some(u)) = up.clone() {
                            self.tab().go(Some(u), ctx);
                        } else if let Some(None) = up.clone() {
                            self.tab().go(None, ctx);
                        }
                    }
                    _ => self.tab().refresh(ctx),
                }
            }
            off += 44.0;
        }
        // The search box at the end, the address between.
        let search_w = (r.width() * 0.26).clamp(200.0, 500.0);
        let sr = egui::Rect::from_center_size(
            f.at_end(r, 8.0, search_w).center(),
            egui::vec2(search_w, 32.0),
        );
        let ar = {
            let a = f.at(
                r,
                off + 4.0,
                (r.width() - off - 4.0 - search_w - 16.0).max(80.0),
            );
            egui::Rect::from_center_size(a.center(), egui::vec2(a.width(), 32.0))
        };
        self.address(ui, ctx, ar, f);
        self.search_box(ui, ctx, sr, f);
    }

    fn address(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, ar: egui::Rect, f: Flow) {
        let p = ui.painter().clone();
        let editing = self.tabs[self.active].editing_path.is_some();
        p.rect_filled(ar, 4.0, FIELD);
        if editing {
            p.rect_stroke(
                ar,
                4.0,
                egui::Stroke::new(1.0, egui::Color32::from_gray(90)),
                egui::StrokeKind::Inside,
            );
            let inner = ar.shrink2(egui::vec2(10.0, 4.0));
            let tab = &mut self.tabs[self.active];
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            if let Some(text) = &mut tab.editing_path {
                let te = child.add(
                    egui::TextEdit::singleline(text)
                        .frame(egui::Frame::NONE)
                        .desired_width(inner.width())
                        .font(egui::FontId::proportional(13.0))
                        .text_color(TEXT),
                );
                te.request_focus();
                if te.lost_focus() {
                    let typed = PathBuf::from(text.trim());
                    tab.editing_path = None;
                    if child.input(|i| i.key_pressed(egui::Key::Enter)) && typed.exists() {
                        if typed.is_dir() {
                            tab.go(Some(typed), ctx);
                        } else {
                            shell_open(&typed);
                        }
                    }
                }
            }
            return;
        }
        // Clicking the empty part types a path.
        let bg = ui.interact(ar, ui.scope_id().with("addr-bg"), egui::Sense::click());
        // The root's icon, then the parts of the path.
        glyph(
            &p,
            egui::pos2(f.x(ar, 20.0), ar.center().y),
            glyph::PC,
            15.0,
            TEXT,
        );
        let mut parts: Vec<(String, Option<PathBuf>)> =
            vec![(t("This PC", "هذا الكمبيوتر الشخصي").to_owned(), None)];
        if let Some(path) = self.tabs[self.active].path.clone() {
            let mut acc = PathBuf::new();
            for comp in path.components() {
                acc.push(comp);
                if matches!(comp, std::path::Component::RootDir) {
                    continue;
                }
                parts.push((self.name_for(&acc), Some(acc.clone())));
            }
        }
        let font = egui::FontId::proportional(13.0);
        let mut off = 38.0;
        let mut target = None;
        let clip = p.with_clip_rect(ar.shrink(1.0));
        // Too long: the first parts give way.
        let widths: Vec<f32> = parts
            .iter()
            .map(|(n, _)| text_w(ui, n, font.clone()) + 16.0 + 22.0)
            .collect();
        let total: f32 = widths.iter().sum::<f32>() + 38.0;
        let mut skip = 0;
        let mut have = total;
        while have > ar.width() - 10.0 && skip + 1 < parts.len() {
            have -= widths[skip];
            skip += 1;
        }
        for (k, (name, path)) in parts.into_iter().enumerate().skip(skip) {
            // Chevron, then the name.
            let cr = f.at(ar, off, 20.0);
            glyph(
                &clip,
                cr.center(),
                if f.rtl {
                    glyph::CHEVRON_LEFT
                } else {
                    glyph::CHEVRON_RIGHT
                },
                9.0,
                SUB,
            );
            off += 22.0;
            let w = widths[k] - 22.0;
            let nr = f.at(ar, off, w).shrink2(egui::vec2(0.0, 3.0));
            let resp = flat(ui, nr, ("crumb", k), true);
            clip.text(
                nr.center(),
                egui::Align2::CENTER_CENTER,
                &name,
                font.clone(),
                TEXT,
            );
            if resp.clicked() {
                target = Some(path.clone());
            }
            off += w;
        }
        if let Some(tg) = target {
            self.tab().go(tg, ctx);
        } else if bg.clicked() {
            let tab = self.tab();
            tab.editing_path = Some(
                tab.path
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default(),
            );
        }
    }

    fn search_box(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, sr: egui::Rect, f: Flow) {
        let p = ui.painter().clone();
        p.rect_filled(sr, 4.0, FIELD);
        // The magnifier at the end.
        let gr = f.at_end(sr, 6.0, 26.0);
        glyph(&p, gr.center(), glyph::SEARCH, 12.0, TEXT);
        let folder = match self.tabs[self.active].path.clone() {
            Some(p0) => self.name_for(&p0),
            None => t("This PC", "هذا الكمبيوتر الشخصي").to_owned(),
        };
        let place = format!("{} {}", t("Search", "بحث في"), folder);
        let inner = f
            .at(sr, 12.0, sr.width() - 44.0)
            .shrink2(egui::vec2(0.0, 6.0));
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let tab = &mut self.tabs[self.active];
        let te = egui::TextEdit::singleline(&mut tab.filter)
            .frame(egui::Frame::NONE)
            .desired_width(inner.width())
            .font(egui::FontId::proportional(13.0))
            .text_color(TEXT);
        let r = child.add(te);
        // The hint, at the reading start (Windows' own place for it).
        if tab.filter.is_empty() && !r.has_focus() {
            p.with_clip_rect(inner).text(
                egui::pos2(f.x(inner, 0.0), inner.center().y),
                f.start_align(),
                place,
                egui::FontId::proportional(13.0),
                SUB,
            );
        }
        if r.changed() {
            tab.search = None;
        }
        if r.lost_focus() && child.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.start_search(ctx);
        }
    }

    /// New, cut, copy, paste, rename, share, delete, sort, view, more; and
    /// the details pane at the end.
    fn command_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, r: egui::Rect, f: Flow) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0.0, BG);
        p.line_segment(
            [
                r.left_bottom() - egui::vec2(0.0, 0.5),
                r.right_bottom() - egui::vec2(0.0, 0.5),
            ],
            egui::Stroke::new(1.0, SEP),
        );
        let sel = self.tabs[self.active].selected.len();
        let in_folder = self.tabs[self.active].path.is_some();
        let font = egui::FontId::proportional(13.0);
        let mut off = 10.0;
        let sep = |off: &mut f32| {
            let x = f.x(r, *off + 6.0);
            p.line_segment(
                [
                    egui::pos2(x, r.center().y - 14.0),
                    egui::pos2(x, r.center().y + 14.0),
                ],
                egui::Stroke::new(1.0, SEP),
            );
            *off += 13.0;
        };
        // A command: icon, optional name, optional chevron.
        let item = |ui: &mut egui::Ui,
                    off: &mut f32,
                    id: &str,
                    g: char,
                    tint: egui::Color32,
                    label: Option<&str>,
                    chevron: bool,
                    on: bool|
         -> (egui::Response, egui::Rect) {
            let lw = label.map_or(0.0, |l| text_w(ui, l, font.clone()) + 8.0);
            let w = 16.0 + 16.0 + lw + if chevron { 16.0 } else { 0.0 };
            let br = egui::Rect::from_center_size(f.at(r, *off, w).center(), egui::vec2(w, 32.0));
            let resp = flat(ui, br, id, on);
            let color = if on { tint } else { DIM };
            glyph(&p, egui::pos2(f.x(br, 16.0), br.center().y), g, 16.0, color);
            if let Some(l) = label {
                p.text(
                    egui::pos2(f.x(br, 30.0), br.center().y),
                    f.start_align(),
                    l,
                    font.clone(),
                    if on { TEXT } else { DIM },
                );
            }
            if chevron {
                glyph(
                    &p,
                    egui::pos2(f.x(br, w - 12.0), br.center().y + 1.0),
                    glyph::CHEVRON_DOWN,
                    8.0,
                    if on { TEXT } else { DIM },
                );
            }
            *off += w + 4.0;
            (resp, br)
        };
        let (new, new_r) = item(
            ui,
            &mut off,
            "cmd-new",
            glyph::ADD,
            BLUE,
            Some(t("New", "جديد")),
            true,
            in_folder,
        );
        if new.clicked() {
            self.drop = Some((Drop::New, new_r));
        }
        sep(&mut off);
        let has = sel > 0;
        if item(ui, &mut off, "cmd-cut", glyph::CUT, TEXT, None, false, has)
            .0
            .clicked()
        {
            self.clip = Clip {
                paths: self.tabs[self.active].selected.clone(),
                cut: true,
            };
        }
        if item(
            ui,
            &mut off,
            "cmd-copy",
            glyph::COPY,
            TEXT,
            None,
            false,
            has,
        )
        .0
        .clicked()
        {
            self.clip = Clip {
                paths: self.tabs[self.active].selected.clone(),
                cut: false,
            };
        }
        let can_paste = !self.clip.paths.is_empty() && in_folder;
        if item(
            ui,
            &mut off,
            "cmd-paste",
            glyph::PASTE,
            TEXT,
            None,
            false,
            can_paste,
        )
        .0
        .clicked()
        {
            self.paste(ctx);
        }
        if item(
            ui,
            &mut off,
            "cmd-rename",
            glyph::RENAME,
            TEXT,
            None,
            false,
            sel == 1,
        )
        .0
        .clicked()
        {
            if let Some(p0) = self.tabs[self.active].selected.first().cloned() {
                let name = p0
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                self.tab().renaming = Some((p0, name));
                self.view = View::Details;
            }
        }
        if item(
            ui,
            &mut off,
            "cmd-share",
            glyph::SHARE,
            TEXT,
            None,
            false,
            has,
        )
        .0
        .clicked()
        {
            // The file's own menu has Windows' Share.
            if let Some(p0) = self.tabs[self.active].selected.first() {
                shell_properties(p0);
            }
        }
        if item(
            ui,
            &mut off,
            "cmd-delete",
            glyph::DELETE,
            TEXT,
            None,
            false,
            has,
        )
        .0
        .clicked()
        {
            self.delete_selected(ctx);
        }
        sep(&mut off);
        let (s, s_r) = item(
            ui,
            &mut off,
            "cmd-sort",
            glyph::SORT,
            BLUE,
            Some(t("Sort", "فرز")),
            true,
            true,
        );
        if s.clicked() {
            self.drop = Some((Drop::Sort, s_r));
        }
        let (v, v_r) = item(
            ui,
            &mut off,
            "cmd-view",
            glyph::VIEW,
            TEXT,
            Some(t("View", "عرض")),
            true,
            true,
        );
        if v.clicked() {
            self.drop = Some((Drop::View, v_r));
        }
        sep(&mut off);
        let (m, m_r) = item(
            ui,
            &mut off,
            "cmd-more",
            glyph::MORE,
            TEXT,
            None,
            false,
            true,
        );
        if m.clicked() {
            self.drop = Some((Drop::More, m_r));
        }
        // The details pane, at the end.
        let label = t("Details", "التفاصيل");
        let w = 16.0 + 16.0 + text_w(ui, label, font.clone()) + 18.0;
        let dr = egui::Rect::from_center_size(f.at_end(r, 10.0, w).center(), egui::vec2(w, 32.0));
        let resp = flat(ui, dr, "cmd-details", true);
        glyph(
            &p,
            egui::pos2(f.x(dr, 16.0), dr.center().y),
            glyph::DETAILS_PANE,
            16.0,
            BLUE,
        );
        p.text(
            egui::pos2(f.x(dr, 30.0), dr.center().y),
            f.start_align(),
            label,
            font,
            TEXT,
        );
        if resp.clicked() {
            let target = self.tabs[self.active]
                .selected
                .first()
                .cloned()
                .or_else(|| self.tabs[self.active].path.clone());
            if let Some(p0) = target {
                shell_properties(&p0);
            }
        }
    }

    /// The open drop-down of the command bar.
    fn drop_menu(&mut self, ctx: &egui::Context, f: Flow) {
        let Some((which, at)) = self.drop else {
            return;
        };
        let pos = if f.rtl {
            egui::pos2(at.right(), at.bottom() + 4.0)
        } else {
            egui::pos2(at.left(), at.bottom() + 4.0)
        };
        let pivot = if f.rtl {
            egui::Align2::RIGHT_TOP
        } else {
            egui::Align2::LEFT_TOP
        };
        let mut close = false;
        let area = egui::Area::new(egui::Id::unique("files-drop"))
            .fixed_pos(pos)
            .pivot(pivot)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                menu_frame().show(ui, |ui| {
                    ui.set_min_width(220.0);
                    match which {
                        Drop::New => {
                            if menu_item(ui, f, Some(glyph::NEW), t("Folder", "مجلد"), false, true)
                            {
                                self.new_folder(ctx);
                                close = true;
                            }
                            if menu_item(ui, f, None, t("Text Document", "مستند نصي"), false, true)
                            {
                                self.new_text(ctx);
                                close = true;
                            }
                        }
                        Drop::Sort => {
                            for (s, en, ar) in [
                                (Sort::Name, "Name", "الاسم"),
                                (Sort::Modified, "Date modified", "تاريخ التعديل"),
                                (Sort::Kind, "Type", "النوع"),
                                (Sort::Size, "Size", "الحجم"),
                            ] {
                                if menu_item(ui, f, None, t(en, ar), self.sort == s, true) {
                                    self.sort = s;
                                    close = true;
                                }
                            }
                            menu_sep(ui);
                            if menu_item(
                                ui,
                                f,
                                None,
                                t("Ascending", "تصاعدي"),
                                self.ascending,
                                true,
                            ) {
                                self.ascending = true;
                                close = true;
                            }
                            if menu_item(
                                ui,
                                f,
                                None,
                                t("Descending", "تنازلي"),
                                !self.ascending,
                                true,
                            ) {
                                self.ascending = false;
                                close = true;
                            }
                        }
                        Drop::View => {
                            if menu_item(
                                ui,
                                f,
                                Some(glyph::TILES),
                                t("Large icons", "أيقونات كبيرة"),
                                self.view == View::Icons,
                                true,
                            ) {
                                self.view = View::Icons;
                                close = true;
                            }
                            if menu_item(
                                ui,
                                f,
                                Some(glyph::LIST),
                                t("Details", "التفاصيل"),
                                self.view == View::Details,
                                true,
                            ) {
                                self.view = View::Details;
                                close = true;
                            }
                            menu_sep(ui);
                            if menu_item(
                                ui,
                                f,
                                None,
                                t("Hidden items", "العناصر المخفية"),
                                self.show_hidden,
                                true,
                            ) {
                                self.show_hidden = !self.show_hidden;
                                close = true;
                            }
                        }
                        Drop::More => {
                            if menu_item(ui, f, None, t("Select all", "تحديد الكل"), false, true)
                            {
                                let all = self.shown().into_iter().map(|e| e.path).collect();
                                self.tab().selected = all;
                                close = true;
                            }
                            if menu_item(
                                ui,
                                f,
                                None,
                                t("Select none", "عدم تحديد أي شيء"),
                                false,
                                true,
                            ) {
                                self.tab().selected.clear();
                                close = true;
                            }
                            if menu_item(
                                ui,
                                f,
                                None,
                                t("Invert selection", "عكس التحديد"),
                                false,
                                true,
                            ) {
                                let sel = self.tabs[self.active].selected.clone();
                                let inv = self
                                    .shown()
                                    .into_iter()
                                    .map(|e| e.path)
                                    .filter(|p| !sel.contains(p))
                                    .collect();
                                self.tab().selected = inv;
                                close = true;
                            }
                            menu_sep(ui);
                            if menu_item(ui, f, None, t("Properties", "خصائص"), false, true) {
                                let target = self.tabs[self.active]
                                    .selected
                                    .first()
                                    .cloned()
                                    .or_else(|| self.tabs[self.active].path.clone());
                                if let Some(p0) = target {
                                    shell_properties(&p0);
                                }
                                close = true;
                            }
                        }
                    }
                });
            });
        let pointer = ctx.input(|i| i.pointer.interact_pos()).unwrap_or_default();
        let clicked_out = ctx.input(|i| i.pointer.any_pressed())
            && !area.response.rect.contains(pointer)
            && !at.contains(pointer);
        if close || clicked_out || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.drop = None;
        }
    }

    fn new_folder(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.tabs[self.active].path.clone() else {
            return;
        };
        let base = t("New folder", "مجلد جديد");
        let mut n = 1;
        let mut target = dir.join(base);
        while target.exists() {
            n += 1;
            target = dir.join(format!("{base} ({n})"));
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

    fn new_text(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.tabs[self.active].path.clone() else {
            return;
        };
        let base = t("New Text Document", "مستند نصي جديد");
        let mut n = 1;
        let mut target = dir.join(format!("{base}.txt"));
        while target.exists() {
            n += 1;
            target = dir.join(format!("{base} ({n}).txt"));
        }
        if std::fs::write(&target, b"").is_ok() {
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

    /// The navigation pane: pinned folders, then This PC and its drives.
    fn nav_pane(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, f: Flow) {
        let mut go: Option<Option<PathBuf>> = None;
        let cur = self.tabs[self.active].path.clone();
        ui.add_space(6.0);
        let places = self.places.clone();
        for (_, path) in &places {
            let name = self.name_for(path);
            let on = cur.as_deref() == Some(path.as_path());
            let icon = self.icon_for(ctx, path, true);
            if nav_row(
                ui,
                f,
                0,
                icon.as_ref(),
                None,
                &name,
                on,
                Some(glyph::PIN),
                None,
            )
            .clicked()
            {
                go = Some(Some(path.clone()));
            }
        }
        ui.add_space(6.0);
        let (r, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
        ui.painter().line_segment(
            [
                egui::pos2(r.left() + 12.0, r.center().y),
                egui::pos2(r.right() - 12.0, r.center().y),
            ],
            egui::Stroke::new(1.0, SEP),
        );
        let pc_on = cur.is_none();
        let resp = nav_row(
            ui,
            f,
            0,
            None,
            Some(glyph::PC),
            t("This PC", "هذا الكمبيوتر الشخصي"),
            pc_on,
            None,
            Some(self.pc_open),
        );
        if resp.clicked() {
            // The chevron folds; the rest opens This PC.
            let chevron_hit = resp.interact_pointer_pos().is_some_and(|pt| {
                let cx = f.x(resp.rect, 14.0);
                (pt.x - cx).abs() < 12.0
            });
            if chevron_hit {
                self.pc_open = !self.pc_open;
            } else {
                go = Some(None);
            }
        }
        if self.pc_open {
            for d in drives() {
                let on = cur.as_deref() == Some(d.path.as_path());
                let name = self.name_for(&d.path);
                let icon = self.icon_for(ctx, &d.path, true);
                if nav_row(ui, f, 1, icon.as_ref(), None, &name, on, None, None).clicked() {
                    go = Some(Some(d.path.clone()));
                }
            }
        }
        if let Some(p) = go {
            self.tab().go(p, ctx);
        }
    }

    /// The tab's title, as File Explorer shows it (the full path).
    fn tab_title(&mut self, i: usize) -> String {
        match self.tabs[i].path.clone() {
            None => t("This PC", "هذا الكمبيوتر الشخصي").to_owned(),
            Some(p) => p.to_string_lossy().to_string(),
        }
    }

    /// Windows' name for a folder or drive, remembered.
    fn name_for(&mut self, path: &Path) -> String {
        if let Some(n) = self.names.get(path) {
            return n.clone();
        }
        let n = tzt_rig::files_look::display_name(path).unwrap_or_else(|| {
            path.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().trim_end_matches('\\').to_string())
        });
        self.names.insert(path.to_path_buf(), n.clone());
        n
    }

    /// Windows' own icon for a file or folder (one per kind of file, or
    /// per file for programs, shortcuts and icons), remembered.
    fn icon_for(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        dir: bool,
    ) -> Option<egui::TextureHandle> {
        let ext = path
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let own = if dir {
            // Drives and Windows' own folders have their own icons.
            path.parent().is_none()
                || self.places.iter().any(|(_, p)| p == path)
                || path.join("desktop.ini").exists()
        } else {
            matches!(
                ext.as_str(),
                "exe" | "ico" | "lnk" | "url" | "cur" | "ani" | "msc" | "appref-ms" | "scr"
            )
        };
        let key = if own {
            format!("p:{}", path.display())
        } else if dir {
            "dir".to_owned()
        } else {
            format!("e:{ext}")
        };
        if let Some(t) = self.icons.get(&key) {
            return t.clone();
        }
        let img = if own {
            tzt_rig::app_icons::shell_icon(&path.to_string_lossy(), None)
        } else if dir {
            tzt_rig::app_icons::shell_icon("folder", Some(true))
        } else {
            tzt_rig::app_icons::shell_icon(&format!("x.{ext}"), Some(false))
        };
        let tex = img.map(|i| ctx.load_texture(key.clone(), i, egui::TextureOptions::LINEAR));
        self.icons.insert(key, tex.clone());
        tex
    }

    /// Windows' type name for a file, remembered per extension.
    fn type_for(&mut self, e: &Entry) -> String {
        if e.kind == "Drive" {
            return t("Local Disk", "قرص محلي").to_owned();
        }
        let key = if e.dir {
            "/".to_owned()
        } else {
            e.path
                .extension()
                .map(|x| x.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        if let Some(t0) = self.types.get(&key) {
            return t0.clone();
        }
        let name = if e.dir {
            "folder".to_owned()
        } else {
            format!("x.{key}")
        };
        let v = tzt_rig::app_icons::shell_type_name(&name, e.dir).unwrap_or_else(|| e.kind.clone());
        self.types.insert(key, v.clone());
        v
    }

    /// The bottom line: how many items, how many chosen, and the views.
    fn status_bar(&mut self, ui: &mut egui::Ui, r: egui::Rect, f: Flow, shown: &[Entry]) {
        let p = ui.painter().clone();
        p.rect_filled(r, 0.0, BG);
        let n = shown.len();
        let sel = &self.tabs[self.active].selected;
        let mut text = if f.rtl {
            format!("{} {}", n, if n == 1 { "عنصر" } else { "عناصر" })
        } else {
            format!("{n} {}", if n == 1 { "item" } else { "items" })
        };
        if !sel.is_empty() {
            let size: u64 = shown
                .iter()
                .filter(|e| !e.dir && sel.contains(&e.path))
                .map(|e| e.size)
                .sum();
            let picked = if f.rtl {
                format!(
                    "تم تحديد {} {}",
                    sel.len(),
                    if sel.len() == 1 {
                        "عنصر"
                    } else {
                        "عناصر"
                    }
                )
            } else {
                format!(
                    "{} {} selected",
                    sel.len(),
                    if sel.len() == 1 { "item" } else { "items" }
                )
            };
            text += "    |    ";
            text += &picked;
            if size > 0 {
                text += "  ";
                text += &human(size);
            }
        }
        let searching = self.tabs[self.active].search.as_ref().is_some_and(|s| {
            !s.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .1
        });
        if searching {
            text += "    |    ";
            text += t("Searching…", "جارٍ البحث…");
        }
        p.text(
            egui::pos2(f.x(r, 14.0), r.center().y),
            f.start_align(),
            text,
            egui::FontId::proportional(12.0),
            TEXT,
        );
        // The two views, at the end.
        for (k, (g, v)) in [(glyph::TILES, View::Icons), (glyph::LIST, View::Details)]
            .into_iter()
            .enumerate()
        {
            let br = egui::Rect::from_center_size(
                f.at_end(r, 8.0 + k as f32 * 28.0, 26.0).center(),
                egui::vec2(26.0, 22.0),
            );
            let on = self.view == v;
            let resp = flat(ui, br, ("view", k), true);
            if on {
                p.rect_filled(br, 4.0, HOVER);
            }
            glyph(&p, br.center(), g, 12.0, TEXT);
            if resp.clicked() {
                self.view = v;
            }
        }
    }
}

fn menu_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(MENU)
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(70)))
        .corner_radius(8)
        .inner_margin(egui::Margin::same(4))
        .shadow(egui::epaint::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: egui::Color32::from_black_alpha(110),
        })
}

fn menu_sep(ui: &mut egui::Ui) {
    let (r, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(r.left() + 4.0, r.center().y),
            egui::pos2(r.right() - 4.0, r.center().y),
        ],
        egui::Stroke::new(1.0, egui::Color32::from_gray(64)),
    );
}

/// One line of a menu: an icon, the name, and a mark when chosen.
fn menu_item(
    ui: &mut egui::Ui,
    f: Flow,
    g: Option<char>,
    text: &str,
    checked: bool,
    enabled: bool,
) -> bool {
    let (r, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(212.0), 34.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let p = ui.painter();
    if enabled && resp.hovered() {
        p.rect_filled(r, 4.0, egui::Color32::from_gray(55));
    }
    let color = if enabled { TEXT } else { DIM };
    if checked {
        glyph(
            p,
            egui::pos2(f.x(r, 16.0), r.center().y),
            glyph::CHECK,
            12.0,
            color,
        );
    } else if let Some(g) = g {
        glyph(p, egui::pos2(f.x(r, 16.0), r.center().y), g, 15.0, color);
    }
    p.text(
        egui::pos2(f.x(r, 40.0), r.center().y),
        f.start_align(),
        text,
        egui::FontId::proportional(13.0),
        color,
    );
    resp.clicked()
}

/// One line of the navigation pane.
#[allow(clippy::too_many_arguments)]
fn nav_row(
    ui: &mut egui::Ui,
    f: Flow,
    indent: u8,
    icon: Option<&egui::TextureHandle>,
    g: Option<char>,
    text: &str,
    on: bool,
    trailing: Option<char>,
    folded: Option<bool>,
) -> egui::Response {
    let (r, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
    let r2 = r.shrink2(egui::vec2(4.0, 1.0));
    let p = ui.painter();
    if on {
        p.rect_filled(r2, 4.0, SELECTED);
    } else if resp.hovered() {
        p.rect_filled(r2, 4.0, HOVER);
    }
    let base = 28.0 + f32::from(indent) * 16.0;
    if let Some(open) = folded {
        glyph(
            p,
            egui::pos2(f.x(r, 14.0), r.center().y),
            if open {
                glyph::CHEVRON_DOWN
            } else if f.rtl {
                glyph::CHEVRON_LEFT
            } else {
                glyph::CHEVRON_RIGHT
            },
            9.0,
            SUB,
        );
    }
    let ic = egui::Rect::from_center_size(
        egui::pos2(f.x(r, base + 8.0), r.center().y),
        egui::vec2(16.0, 16.0),
    );
    if let Some(tex) = icon {
        egui::Image::new(tex).paint_at(ui, ic);
    } else if let Some(g) = g {
        glyph(ui.painter(), ic.center(), g, 15.0, TEXT);
    }
    let p = ui.painter();
    p.with_clip_rect(r2).text(
        egui::pos2(f.x(r, base + 24.0), r.center().y),
        f.start_align(),
        text,
        egui::FontId::proportional(13.0),
        TEXT,
    );
    if let Some(g) = trailing {
        glyph(
            p,
            egui::pos2(f.x(r, r.width() - 18.0), r.center().y),
            g,
            11.0,
            SUB,
        );
    }
    resp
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

    fn details(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, shown: &[Entry], f: Flow) {
        let w = ui.available_width();
        // Name, date modified, type, size: like File Explorer's widths.
        let cols = [
            (w * 0.42).max(200.0),
            170.0_f32.min(w * 0.22),
            150.0_f32.min(w * 0.2),
            100.0_f32.min(w * 0.14),
        ];
        let font = egui::FontId::proportional(12.5);
        // The header: click to sort.
        let (hr, _) = ui.allocate_exact_size(egui::vec2(w, 32.0), egui::Sense::hover());
        let mut off = 0.0;
        for (k, (en, ar, sort)) in [
            ("Name", "الاسم", Sort::Name),
            ("Date modified", "تاريخ التعديل", Sort::Modified),
            ("Type", "النوع", Sort::Kind),
            ("Size", "الحجم", Sort::Size),
        ]
        .into_iter()
        .enumerate()
        {
            let cr = f.at(hr, off, cols[k]);
            let resp = ui.interact(cr, ui.scope_id().with(("col", k)), egui::Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(cr, 0.0, HOVER);
            }
            ui.painter().text(
                egui::pos2(f.x(cr, if k == 0 { 36.0 } else { 10.0 }), cr.center().y),
                f.start_align(),
                t(en, ar),
                font.clone(),
                TEXT,
            );
            if self.sort == sort {
                glyph(
                    ui.painter(),
                    egui::pos2(cr.center().x, cr.top() + 5.0),
                    if self.ascending {
                        glyph::CHEVRON_UP
                    } else {
                        glyph::CHEVRON_DOWN
                    },
                    7.0,
                    SUB,
                );
            }
            // The column's divider.
            let x = f.x(hr, off + cols[k]);
            ui.painter().line_segment(
                [
                    egui::pos2(x, cr.top() + 4.0),
                    egui::pos2(x, cr.bottom() - 4.0),
                ],
                egui::Stroke::new(1.0, SEP),
            );
            if resp.clicked() {
                if self.sort == sort {
                    self.ascending = !self.ascending;
                } else {
                    self.sort = sort;
                    self.ascending = true;
                }
            }
            off += cols[k];
        }
        let rh = 30.0;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, rh, shown.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in range {
                    let e = &shown[i];
                    let (r, resp) =
                        ui.allocate_exact_size(egui::vec2(w, rh), egui::Sense::click_and_drag());
                    let sel = self.tabs[self.active].selected.contains(&e.path);
                    let fill = match (sel, resp.hovered()) {
                        (true, true) => SELECTED_HOVER,
                        (true, false) => SELECTED,
                        (false, true) => HOVER,
                        _ => egui::Color32::TRANSPARENT,
                    };
                    ui.painter()
                        .rect_filled(r.shrink2(egui::vec2(0.0, 1.0)), 4.0, fill);
                    let icon = egui::Rect::from_center_size(
                        egui::pos2(f.x(r, 18.0), r.center().y),
                        egui::vec2(16.0, 16.0),
                    );
                    if let Some(tex) = self.icon_for(ctx, &e.path, e.dir) {
                        let tint = if self.clip.cut && self.clip.paths.contains(&e.path) {
                            egui::Color32::from_white_alpha(120)
                        } else if e.hidden {
                            egui::Color32::from_white_alpha(150)
                        } else {
                            egui::Color32::WHITE
                        };
                        egui::Image::new(&tex).tint(tint).paint_at(ui, icon);
                    }
                    let renaming = self.tabs[self.active]
                        .renaming
                        .as_ref()
                        .is_some_and(|(p, _)| *p == e.path);
                    let name_r = f.at(r, 32.0, cols[0] - 40.0).shrink2(egui::vec2(0.0, 3.0));
                    if renaming {
                        let mut done = None;
                        if let Some((_, text)) = &mut self.tabs[self.active].renaming {
                            let te = ui.put(
                                name_r,
                                egui::TextEdit::singleline(text)
                                    .font(font.clone())
                                    .text_color(TEXT),
                            );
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
                        let name = if e.kind == "Drive" {
                            self.name_for(&e.path)
                        } else {
                            e.name.clone()
                        };
                        ui.painter().with_clip_rect(name_r).text(
                            egui::pos2(f.x(r, 36.0), r.center().y),
                            f.start_align(),
                            name,
                            font.clone(),
                            TEXT,
                        );
                    }
                    let date = e
                        .modified
                        .map(tzt_rig::files_look::date_text)
                        .unwrap_or_default();
                    let kind = self.type_for(e);
                    let size = if e.dir { String::new() } else { human(e.size) };
                    let mut x = cols[0];
                    for (k, text) in [(1, date), (2, kind), (3, size)] {
                        let cr = f.at(r, x, cols[k]);
                        ui.painter()
                            .with_clip_rect(cr.shrink2(egui::vec2(4.0, 0.0)))
                            .text(
                                egui::pos2(f.x(cr, 10.0), r.center().y),
                                f.start_align(),
                                text,
                                font.clone(),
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
                                SELECTED
                            } else if resp.hovered() {
                                HOVER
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
                                if let Some(tex) = self.icon_for(ctx, &e.path, e.dir) {
                                    egui::Image::new(&tex).paint_at(
                                        ui,
                                        egui::Rect::from_center_size(
                                            pic.center(),
                                            egui::vec2(64.0, 64.0),
                                        ),
                                    );
                                }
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

    fn context_menu(&mut self, ctx: &egui::Context, f: Flow) {
        let Some((pos, on)) = self.menu.clone() else {
            return;
        };
        let mut close = false;
        let area = egui::Area::new(egui::Id::unique("files-menu"))
            .fixed_pos(pos)
            .pivot(if f.rtl {
                egui::Align2::RIGHT_TOP
            } else {
                egui::Align2::LEFT_TOP
            })
            .constrain(true)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                menu_frame().show(ui, |ui| {
                    ui.set_min_width(230.0);
                    let has = on.is_some();
                    let in_folder = self.tabs[self.active].path.is_some();
                    let sel = self.tabs[self.active].selected.clone();
                    if has {
                        // The icons row of Windows 11's menu, as lines.
                        if menu_item(ui, f, Some(glyph::CUT), t("Cut", "قص"), false, true) {
                            self.clip = Clip {
                                paths: sel.clone(),
                                cut: true,
                            };
                            close = true;
                        }
                        if menu_item(ui, f, Some(glyph::COPY), t("Copy", "نسخ"), false, true) {
                            self.clip = Clip {
                                paths: sel.clone(),
                                cut: false,
                            };
                            close = true;
                        }
                        if menu_item(
                            ui,
                            f,
                            Some(glyph::RENAME),
                            t("Rename", "إعادة تسمية"),
                            false,
                            sel.len() == 1,
                        ) {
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
                        if menu_item(ui, f, Some(glyph::DELETE), t("Delete", "حذف"), false, true)
                        {
                            self.delete_selected(ctx);
                            close = true;
                        }
                        menu_sep(ui);
                        if menu_item(ui, f, None, t("Open", "فتح"), false, true) {
                            if let Some(p) = &on {
                                if p.is_dir() {
                                    self.tab().go(Some(p.clone()), ctx);
                                } else {
                                    shell_open(p);
                                }
                            }
                            close = true;
                        }
                        if menu_item(
                            ui,
                            f,
                            None,
                            t("Open in new tab", "فتح في علامة تبويب جديدة"),
                            false,
                            on.as_ref().is_some_and(|p| p.is_dir()),
                        ) {
                            if let Some(p) = &on {
                                self.tabs.push(Tab::new(Some(p.clone()), ctx));
                                self.active = self.tabs.len() - 1;
                            }
                            close = true;
                        }
                        if menu_item(ui, f, None, t("Copy as path", "نسخ كمسار"), false, true)
                        {
                            let text = sel
                                .iter()
                                .map(|p| format!("\"{}\"", p.display()))
                                .collect::<Vec<_>>()
                                .join("\r\n");
                            ctx.copy_text(text);
                            close = true;
                        }
                    } else {
                        menu_item(ui, f, Some(glyph::VIEW), t("View", "عرض"), false, false);
                        if menu_item(
                            ui,
                            f,
                            Some(glyph::REFRESH),
                            t("Refresh", "تحديث"),
                            false,
                            true,
                        ) {
                            self.tab().refresh(ctx);
                            close = true;
                        }
                        menu_sep(ui);
                        if menu_item(
                            ui,
                            f,
                            Some(glyph::PASTE),
                            t("Paste", "لصق"),
                            false,
                            !self.clip.paths.is_empty() && in_folder,
                        ) {
                            self.paste(ctx);
                            close = true;
                        }
                        if menu_item(
                            ui,
                            f,
                            Some(glyph::NEW),
                            t("New folder", "مجلد جديد"),
                            false,
                            in_folder,
                        ) {
                            self.new_folder(ctx);
                            close = true;
                        }
                    }
                    menu_sep(ui);
                    if menu_item(
                        ui,
                        f,
                        Some(glyph::DETAILS_PANE),
                        t("Properties", "خصائص"),
                        false,
                        true,
                    ) {
                        let p = on.clone().or_else(|| self.tabs[self.active].path.clone());
                        if let Some(p) = p {
                            shell_properties(&p);
                        }
                        close = true;
                    }
                });
            });
        let clicked_out = ctx.input(|i| i.pointer.any_pressed())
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
    // Also File Explorer's own forms: `/select,<file>` opens the folder with
    // the file chosen, `/e,<folder>` and `/root,<folder>` open the folder.
    let arg = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let mut arg = arg.trim().trim_matches('"').to_string();
    for prefix in ["/select,", "/e,", "/root,", "/n,"] {
        if let Some(rest) = arg.strip_prefix(prefix) {
            arg = rest.trim().trim_matches('"').to_string();
        }
    }
    let given = (!arg.is_empty() && !arg.starts_with("::")).then(|| PathBuf::from(&arg));
    let (start, select) = match given {
        Some(p) if p.is_dir() => (Some(p), None),
        Some(p) if p.exists() => (p.parent().map(Path::to_path_buf), Some(p)),
        _ => (None, None),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("VANTA Files")
            .with_decorations(false)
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
        Box::new(move |cc| {
            let mut app = App::new(cc, start);
            if let Some(file) = select {
                app.tabs[0].selected = vec![file];
            }
            Ok(Box::new(app))
        }),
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
