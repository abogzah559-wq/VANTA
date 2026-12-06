//! VANTA Dock: a row of programs along the bottom of the screen — the ones
//! pinned to it and the ones open now — in VANTA's look. A click opens a
//! program or brings its window forward (a second click puts it away);
//! right-click pins, unpins, moves or closes. Programs dropped on it are
//! pinned.
//!
//! Its own small program, started with Windows once turned on in VANTA's
//! Aesthetics page, so it keeps working with VANTA closed. Its settings
//! live in `%APPDATA%\com.vanta.app\dock.json` and are read again when
//! VANTA changes them.
//!
//! Written from scratch for VANTA; the idea follows opentaskbar
//! (MIT, © its authors).

#![cfg_attr(not(test), windows_subsystem = "windows")]
#![allow(unsafe_code)]

use eframe::egui::{self, pos2, vec2, Color32, Rect, Stroke};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use tzt_rig::dock_link::{read_settings, settings_path, write_settings, DockSettings};

fn modified(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

// ── Windows ─────────────────────────────────────────────────────────────────

#[cfg(windows)]
mod win {
    use std::path::Path;
    use windows::core::{BOOL, HSTRING, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT, SIZE, WPARAM};
    use windows::Win32::Graphics::Dwm::{
        DwmGetWindowAttribute, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail,
        DwmUnregisterThumbnail, DwmUpdateThumbnailProperties, DWMWA_CLOAKED,
        DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY, DWM_TNP_RECTDESTINATION,
        DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
    };
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetMonitorInfoW, GetObjectW,
        MonitorFromWindow, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
    };
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::Threading::{
        GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, ShellExecuteW, SIIGBF_BIGGERSIZEOK,
        SIIGBF_ICONONLY,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// A window someone would switch to.
    #[derive(Clone)]
    pub struct Window {
        pub hwnd: isize,
        pub exe: String,
    }

    fn exe_of(pid: u32) -> Option<String> {
        // SAFETY: a query-only handle, closed below; a sized buffer.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                h,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = CloseHandle(h);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    fn pid_of(h: HWND) -> u32 {
        let mut pid = 0;
        // SAFETY: a window handle; the pid written into a local.
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        pid
    }

    /// The program behind a Store app's frame window.
    fn store_app_pid(frame: HWND) -> Option<u32> {
        struct Seek {
            frame_pid: u32,
            found: u32,
        }
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: l is the Seek below, alive for the walk.
            let s = unsafe { &mut *(l.0 as *mut Seek) };
            let pid = pid_of(h);
            if pid != s.frame_pid {
                s.found = pid;
                return false.into();
            }
            true.into()
        }
        let mut seek = Seek {
            frame_pid: pid_of(frame),
            found: 0,
        };
        // SAFETY: the callback only touches `seek`, alive for the call.
        let _ = unsafe {
            EnumChildWindows(
                Some(frame),
                Some(each),
                LPARAM(&mut seek as *mut Seek as isize),
            )
        };
        (seek.found != 0).then_some(seek.found)
    }

    fn switchable(h: HWND, own: u32) -> bool {
        // SAFETY: read-only queries on a window from EnumWindows.
        unsafe {
            if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
                return false;
            }
            if GetWindow(h, GW_OWNER)
                .map(|o| !o.is_invalid())
                .unwrap_or(false)
            {
                return false;
            }
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
            if ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 {
                return false;
            }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4);
            cloaked == 0 && pid_of(h) != own
        }
    }

    /// The windows open now, front to back.
    pub fn windows() -> Vec<Window> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            // SAFETY: l is the Vec below, alive for the walk.
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `all`, alive for the call.
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut Vec<HWND> as isize)) };
        // SAFETY: no arguments.
        let own = unsafe { GetCurrentProcessId() };
        let mut out = Vec::new();
        for h in all {
            if !switchable(h, own) {
                continue;
            }
            let mut pid = pid_of(h);
            let Some(mut exe) = exe_of(pid) else { continue };
            if exe
                .to_ascii_lowercase()
                .ends_with("\\applicationframehost.exe")
            {
                if let Some(p) = store_app_pid(h) {
                    pid = p;
                    if let Some(e) = exe_of(pid) {
                        exe = e;
                    }
                }
            }
            out.push(Window {
                hwnd: h.0 as isize,
                exe,
            });
        }
        out
    }

    pub fn foreground() -> isize {
        // SAFETY: no arguments.
        unsafe { GetForegroundWindow().0 as isize }
    }

    pub fn is_minimized(h: isize) -> bool {
        // SAFETY: a plain query.
        unsafe { IsIconic(HWND(h as _)).as_bool() }
    }

    pub fn bring(h: isize) {
        let h = HWND(h as _);
        // SAFETY: plain calls on a window handle; this process just got
        // the click, so Windows lets it choose the foreground.
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            let _ = SetForegroundWindow(h);
        }
    }

    pub fn minimize(h: isize) {
        // SAFETY: a plain call.
        let _ = unsafe { ShowWindow(HWND(h as _), SW_MINIMIZE) };
    }

    pub fn close(h: isize) {
        // SAFETY: asks the window to close, as its own close button does.
        let _ = unsafe { PostMessageW(Some(HWND(h as _)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }

    pub fn open(path: &str) {
        let file = HSTRING::from(path);
        let dir = Path::new(path)
            .parent()
            .map(|d| HSTRING::from(d.as_os_str()))
            .unwrap_or_default();
        // SAFETY: strings alive for the call.
        unsafe {
            ShellExecuteW(
                None,
                &HSTRING::from("open"),
                &file,
                PCWSTR::null(),
                &dir,
                SW_SHOWNORMAL,
            )
        };
    }

    /// The program a shortcut (.lnk) starts, when it is a program.
    pub fn shortcut_target(path: &str) -> Option<String> {
        use windows::core::Interface;
        use windows::Win32::System::Com::{
            CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        if !path.to_ascii_lowercase().ends_with(".lnk") {
            return None;
        }
        // SAFETY: COM on this thread; a sized buffer for the target.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let file: IPersistFile = link.cast().ok()?;
            file.Load(&HSTRING::from(path), STGM_READ).ok()?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
            let end = buf.iter().position(|&c| c == 0).unwrap_or(0);
            let target = String::from_utf16_lossy(&buf[..end]);
            target
                .to_ascii_lowercase()
                .ends_with(".exe")
                .then_some(target)
        }
    }

    /// The main screen's working area and its full area, in pixels.
    pub fn screen(h: isize) -> (RECT, RECT) {
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a sized struct.
        unsafe {
            let m = MonitorFromWindow(HWND(h as _), MONITOR_DEFAULTTOPRIMARY);
            let _ = GetMonitorInfoW(m, &mut mi);
        }
        (mi.rcWork, mi.rcMonitor)
    }

    pub fn cursor() -> (i32, i32) {
        let mut p = POINT::default();
        // SAFETY: a local out value.
        let _ = unsafe { GetCursorPos(&mut p) };
        (p.x, p.y)
    }

    /// True when the front window covers its whole screen (a game, a video).
    pub fn fullscreen_in_front() -> bool {
        // SAFETY: read-only queries.
        unsafe {
            let h = GetForegroundWindow();
            if h.is_invalid() {
                return false;
            }
            let mut name = [0u16; 32];
            let n = GetClassNameW(h, &mut name) as usize;
            let class = String::from_utf16_lossy(&name[..n]);
            if class == "Progman" || class == "WorkerW" || class == "Shell_TrayWnd" {
                return false;
            }
            let mut r = RECT::default();
            if GetWindowRect(h, &mut r).is_err() {
                return false;
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let m = MonitorFromWindow(h, MONITOR_DEFAULTTOPRIMARY);
            let _ = GetMonitorInfoW(m, &mut mi);
            let s = mi.rcMonitor;
            r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom
        }
    }

    /// Clicks don't take the keyboard from the program in use, and the dock
    /// stays out of the taskbar and Alt+Tab.
    pub fn make_dock_window(h: isize) {
        let h = HWND(h as _);
        // SAFETY: style bits on our own window.
        unsafe {
            let ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
            SetWindowLongPtrW(
                h,
                GWL_EXSTYLE,
                ex | (WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) as isize,
            );
        }
        tzt_rig::win_opacity::set_no_redirection_bitmap(h.0 as isize);
    }

    /// What a window's title bar says.
    pub fn title(h: isize) -> String {
        let mut buf = [0u16; 256];
        // SAFETY: a sized buffer; a dead window gives nothing.
        let n = unsafe { GetWindowTextW(HWND(h as _), &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    /// Asks Windows to draw `source`, live and small, on the dock's window:
    /// its handle for that picture and the source's size. Windows draws it;
    /// nothing is copied or read by the dock.
    pub fn thumbnail(dock: isize, source: isize) -> Option<(isize, (i32, i32))> {
        // SAFETY: two window handles; the handle given back is released by
        // `drop_thumbnail`.
        unsafe {
            let thumb = DwmRegisterThumbnail(HWND(dock as _), HWND(source as _)).ok()?;
            match DwmQueryThumbnailSourceSize(thumb) {
                Ok(size) if size.cx > 0 && size.cy > 0 => Some((thumb, (size.cx, size.cy))),
                _ => {
                    let _ = DwmUnregisterThumbnail(thumb);
                    None
                }
            }
        }
    }

    /// Where on the dock's window (its own pixels) the picture is drawn, and
    /// how solid.
    pub fn place_thumbnail(thumb: isize, [left, top, right, bottom]: [i32; 4], opacity: u8) {
        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: RECT {
                left,
                top,
                right,
                bottom,
            },
            opacity,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };
        // SAFETY: a handle from `thumbnail` and a filled struct.
        let _ = unsafe { DwmUpdateThumbnailProperties(thumb, &props) };
    }

    pub fn drop_thumbnail(thumb: isize) {
        // SAFETY: a handle from `thumbnail`, released once.
        let _ = unsafe { DwmUnregisterThumbnail(thumb) };
    }

    /// A program's icon, large and with its own transparency (RGBA,
    /// premultiplied).
    pub fn icon(path: &str, size: i32) -> Option<(Vec<u8>, u32, u32)> {
        // SAFETY: COM on this thread; the bitmap is read into a sized
        // buffer and deleted; the DC is deleted.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let item: IShellItemImageFactory =
                SHCreateItemFromParsingName(&HSTRING::from(path), None).ok()?;
            let bmp = item
                .GetImage(
                    SIZE { cx: size, cy: size },
                    SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
                )
                .ok()?;
            let mut info = BITMAP::default();
            GetObjectW(
                bmp.into(),
                std::mem::size_of::<BITMAP>() as i32,
                Some(&mut info as *mut _ as *mut _),
            );
            let (w, h) = (info.bmWidth.max(0) as u32, info.bmHeight.unsigned_abs());
            if w == 0 || h == 0 {
                let _ = DeleteObject(bmp.into());
                return None;
            }
            let mut bi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut buf = vec![0u8; (w * h * 4) as usize];
            let dc = CreateCompatibleDC(None);
            let lines = GetDIBits(
                dc,
                bmp,
                0,
                h,
                Some(buf.as_mut_ptr().cast()),
                &mut bi,
                DIB_RGB_COLORS,
            );
            let _ = DeleteDC(dc);
            let _ = DeleteObject(bmp.into());
            if lines == 0 {
                return None;
            }
            let has_alpha = buf.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
            for px in buf.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
                if !has_alpha {
                    px[3] = 255;
                }
            }
            Some((buf, w, h))
        }
    }
}

// ── The dock ────────────────────────────────────────────────────────────────

const FILL: Color32 = Color32::from_rgba_premultiplied(18, 19, 23, 214);
const EDGE: Color32 = Color32::from_rgba_premultiplied(60, 62, 70, 90);
const DOT: Color32 = Color32::from_rgb(200, 206, 220);

/// A program's icon read on a thread: its path and the pixels.
type IconMsg = (String, Option<(Vec<u8>, u32, u32)>);

/// One place on the dock.
struct Slot {
    exe: String,
    pinned: bool,
    windows: Vec<isize>,
}

/// One window's small live picture.
struct Shot {
    hwnd: isize,
    /// Windows' handle for the picture.
    thumb: isize,
    /// The picture's size on the dock, in points.
    size: egui::Vec2,
    title: String,
    /// Where it was last put (pixels) and how solid: Windows is told again
    /// only when that changes.
    placed: Option<([i32; 4], u8)>,
}

/// The pictures of one program's windows, above its icon. They exist only
/// while the pointer rests there.
struct Preview {
    exe: String,
    windows: Vec<isize>,
    shots: Vec<Shot>,
    opened: Instant,
}

impl Drop for Preview {
    fn drop(&mut self) {
        #[cfg(windows)]
        for shot in &self.shots {
            win::drop_thumbnail(shot.thumb);
        }
    }
}

/// The largest a picture is drawn, in points.
const SHOT_BOX: egui::Vec2 = vec2(192.0, 108.0);
/// Around a picture in its card, and the room for the title under it.
const SHOT_PAD: f32 = 8.0;
const SHOT_TITLE: f32 = 22.0;
const SHOT_GAP: f32 = 8.0;
/// How many windows of one program are pictured.
const SHOTS_MOST: usize = 4;
/// How long the pointer rests on an icon before its windows are pictured.
const REST: Duration = Duration::from_millis(350);

/// A window's picture fitted into the box, keeping its shape; a very
/// narrow or flat window still gets a picture wide and tall enough to see.
fn fitted(source: (i32, i32)) -> egui::Vec2 {
    let (w, h) = (source.0.max(1) as f32, source.1.max(1) as f32);
    let k = (SHOT_BOX.x / w).min(SHOT_BOX.y / h);
    vec2((w * k).clamp(64.0, SHOT_BOX.x), (h * k).clamp(36.0, SHOT_BOX.y))
}

/// The cards' whole width and height for pictures of these sizes.
fn cards_size(sizes: &[egui::Vec2]) -> egui::Vec2 {
    if sizes.is_empty() {
        return egui::Vec2::ZERO;
    }
    let w: f32 = sizes.iter().map(|s| s.x + SHOT_PAD * 2.0).sum::<f32>()
        + SHOT_GAP * (sizes.len() - 1) as f32;
    vec2(w, SHOT_BOX.y + SHOT_PAD * 2.0 + SHOT_TITLE)
}

struct Dock {
    /// The program the pointer rests on, and since when.
    rest: Option<(String, Instant)>,
    preview: Option<Preview>,
    settings: DockSettings,
    settings_seen: Option<SystemTime>,
    slots: Vec<Slot>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    icon_rx: std::sync::mpsc::Receiver<IconMsg>,
    icon_tx: std::sync::mpsc::Sender<IconMsg>,
    hwnd: isize,
    last_scan: Instant,
    /// Where each program's next click goes, for cycling its windows.
    cycle: HashMap<String, usize>,
    /// 0 = shown, 1 = tucked away.
    tuck: f32,
    /// Shown while hiding is on: the pointer reached the bottom edge and
    /// hasn't left the dock since.
    revealed: bool,
    /// A right-click menu is open: the window grows upwards to hold it.
    menu_open: bool,
    size_sent: Option<(egui::Vec2, egui::Pos2)>,
    names: HashMap<String, String>,
}

impl Dock {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx
            .set_fonts(tzt_rig::fonts::app_font_definitions());
        let (icon_tx, icon_rx) = std::sync::mpsc::channel();
        let settings_seen = settings_path().as_deref().and_then(modified);
        Self {
            rest: None,
            preview: None,
            settings: read_settings(),
            settings_seen,
            slots: Vec::new(),
            icons: HashMap::new(),
            icon_rx,
            icon_tx,
            hwnd: 0,
            last_scan: Instant::now() - Duration::from_secs(10),
            cycle: HashMap::new(),
            tuck: 0.0,
            revealed: false,
            menu_open: false,
            size_sent: None,
            names: HashMap::new(),
        }
    }

    fn rescan(&mut self) {
        #[cfg(windows)]
        let open = win::windows();
        let mut slots: Vec<Slot> = self
            .settings
            .pinned
            .iter()
            .map(|p| Slot {
                exe: p.clone(),
                pinned: true,
                windows: Vec::new(),
            })
            .collect();
        #[cfg(windows)]
        for w in open {
            match slots
                .iter_mut()
                .find(|s| s.exe.eq_ignore_ascii_case(&w.exe))
            {
                Some(s) => s.windows.push(w.hwnd),
                None => slots.push(Slot {
                    exe: w.exe,
                    pinned: false,
                    windows: vec![w.hwnd],
                }),
            }
        }
        self.slots = slots;
        self.last_scan = Instant::now();
    }

    fn icon(&mut self, ctx: &egui::Context, exe: &str) -> Option<egui::TextureHandle> {
        while let Ok((key, px)) = self.icon_rx.try_recv() {
            let tex = px.map(|(px, w, h)| {
                ctx.load_texture(
                    format!("dock:{key}"),
                    egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &px),
                    egui::TextureOptions::LINEAR,
                )
            });
            self.icons.insert(key, tex);
        }
        if let Some(t) = self.icons.get(exe) {
            return t.clone();
        }
        self.icons.insert(exe.to_owned(), None);
        let tx = self.icon_tx.clone();
        let key = exe.to_owned();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            #[cfg(windows)]
            let px = win::icon(&key, 128);
            #[cfg(not(windows))]
            let px = None;
            let _ = tx.send((key, px));
            ctx.request_repaint();
        });
        None
    }

    fn name(&mut self, exe: &str) -> String {
        if let Some(n) = self.names.get(exe) {
            return n.clone();
        }
        let n = tzt_rig::app_icons::file_description(exe)
            .filter(|d| !d.trim().is_empty())
            .unwrap_or_else(|| {
                Path::new(exe)
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
        self.names.insert(exe.to_owned(), n.clone());
        n
    }

    fn click(&mut self, i: usize) {
        let Some(slot) = self.slots.get(i) else {
            return;
        };
        #[cfg(windows)]
        {
            if slot.windows.is_empty() {
                win::open(&slot.exe);
                return;
            }
            let front = win::foreground();
            if slot.windows.len() == 1 {
                let h = slot.windows[0];
                if h == front && !win::is_minimized(h) {
                    win::minimize(h);
                } else {
                    win::bring(h);
                }
                return;
            }
            // Several windows: each click brings the next one.
            let n = self.cycle.entry(slot.exe.clone()).or_insert(0);
            *n = (*n + 1) % slot.windows.len();
            win::bring(slot.windows[*n]);
        }
    }

    /// Pictures the windows of the program at `i`.
    fn open_preview(&mut self, i: usize) {
        let Some(slot) = self.slots.get(i) else {
            return;
        };
        #[allow(unused_mut)]
        let mut shots = Vec::new();
        #[cfg(windows)]
        for &hwnd in slot.windows.iter().take(SHOTS_MOST) {
            if let Some((thumb, source)) = win::thumbnail(self.hwnd, hwnd) {
                shots.push(Shot {
                    hwnd,
                    thumb,
                    size: fitted(source),
                    title: win::title(hwnd),
                    placed: None,
                });
            }
        }
        self.preview = (!shots.is_empty()).then(|| Preview {
            exe: slot.exe.clone(),
            windows: slot.windows.clone(),
            shots,
            opened: Instant::now(),
        });
        self.size_sent = None;
    }

    fn save(&mut self) {
        write_settings(&self.settings);
        self.settings_seen = settings_path().as_deref().and_then(modified);
        self.rescan();
    }
}

impl eframe::App for Dock {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        #[cfg(windows)]
        if self.hwnd == 0 {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            if let Ok(h) = frame.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    self.hwnd = w.hwnd.get();
                    win::make_dock_window(self.hwnd);
                }
            }
        }
        let _ = frame;

        // Settings changed by VANTA.
        let seen = settings_path().as_deref().and_then(modified);
        if seen != self.settings_seen {
            self.settings_seen = seen;
            self.settings = read_settings();
            self.size_sent = None;
            self.rescan();
        }
        if self.last_scan.elapsed() > Duration::from_millis(700) {
            self.rescan();
        }

        // Programs dropped on the dock are pinned.
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        for p in dropped {
            let ok = p
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk"));
            #[allow(unused_mut)]
            let mut s = p.to_string_lossy().to_string();
            // A shortcut is pinned as the program it starts, so the open
            // program and the pin are one place on the dock.
            #[cfg(windows)]
            if let Some(target) = win::shortcut_target(&s) {
                s = target;
            }
            if ok
                && !self
                    .settings
                    .pinned
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(&s))
            {
                self.settings.pinned.push(s);
                self.save();
            }
        }

        let ppp = ctx.pixels_per_point();
        let size = self.settings.size.clamp(28.0, 80.0);
        let gap = (size * 0.22).round();
        let pad = (size * 0.26).round();
        let grow = if self.settings.magnify {
            size * 0.55
        } else {
            0.0
        };
        let n = self.slots.len().max(1) as f32;
        let bar_w = n * size + (n - 1.0) * gap + pad * 2.0;
        let bar_h = size + pad * 2.0;
        let cards = self.preview.as_ref().map_or(egui::Vec2::ZERO, |pv| {
            cards_size(&pv.shots.iter().map(|s| s.size).collect::<Vec<_>>())
        });
        let win_w = (bar_w + grow * 2.0).max(cards.x + 24.0);
        let low_h = bar_h + grow + 34.0;
        let win_h = low_h
            + if self.menu_open { 240.0 } else { 0.0 }
            + if cards.y > 0.0 { cards.y + 12.0 } else { 0.0 };

        // Where it sits: centred above the taskbar, tucked away when asked.
        #[cfg(windows)]
        {
            let (work, mon) = win::screen(self.hwnd);
            let (cx, cy) = win::cursor();
            let hide_full = self.settings.hide_fullscreen && win::fullscreen_in_front();
            let on_screen = cx >= mon.left && cx < mon.right;
            let pointer_on = ctx.input(|i| i.pointer.hover_pos().is_some());
            // Shown once the pointer touches the bottom edge, kept while it
            // stays on the dock (or a menu is open), hidden when it leaves.
            if on_screen && cy >= work.bottom - 3 {
                self.revealed = true;
            } else if !pointer_on && !self.menu_open && self.preview.is_none() {
                let band = work.bottom as f32 - (bar_h + grow + 12.0) * ppp;
                if (cy as f32) < band || !on_screen {
                    self.revealed = false;
                }
            }
            let want_tuck = if hide_full || (self.settings.autohide && !self.revealed) {
                1.0
            } else {
                0.0
            };
            self.tuck = ctx.animate_value_with_time(egui::Id::unique("dock-tuck"), want_tuck, 0.2);
            let left = (work.left + work.right) as f32 / 2.0 / ppp - win_w / 2.0;
            let shown_top = work.bottom as f32 / ppp - win_h - 6.0;
            let hidden_top = work.bottom as f32 / ppp - 3.0;
            let top = shown_top + (hidden_top - shown_top) * self.tuck;
            let want = (vec2(win_w, win_h), pos2(left.round(), top.round()));
            if self.size_sent != Some(want) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want.0));
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(want.1));
                self.size_sent = Some(want);
            }
            ctx.request_repaint_after(Duration::from_millis(
                if self.tuck > 0.0 && self.tuck < 1.0 {
                    16
                } else {
                    120
                },
            ));
        }

        let full = ui.max_rect();
        let bar = Rect::from_min_size(
            pos2(full.center().x - bar_w / 2.0, full.bottom() - bar_h - 4.0),
            vec2(bar_w, bar_h),
        );
        let p = ui.painter().clone();
        // Soft shadow, then the glass.
        for k in 1..=6 {
            let k = k as f32;
            p.rect_filled(
                bar.expand(k * 1.5).translate(vec2(0.0, 2.0)),
                size * 0.42 + k,
                Color32::from_black_alpha((26.0 / k) as u8),
            );
        }
        p.rect_filled(bar, size * 0.42, FILL);
        p.rect_stroke(
            bar,
            size * 0.42,
            Stroke::new(1.0, EDGE),
            egui::StrokeKind::Inside,
        );
        // A thin bright line along the top, like light on glass.
        p.line_segment(
            [
                pos2(bar.left() + size * 0.5, bar.top() + 0.5),
                pos2(bar.right() - size * 0.5, bar.top() + 0.5),
            ],
            Stroke::new(1.0, Color32::from_white_alpha(18)),
        );

        let hover = ctx.input(|i| i.pointer.hover_pos());
        let front = {
            #[cfg(windows)]
            {
                win::foreground()
            }
            #[cfg(not(windows))]
            {
                0
            }
        };
        let mut clicked = None;
        let mut menu_open = false;
        let mut tip: Option<(Rect, String)> = None;
        let mut rested: Option<(usize, Rect)> = None;
        let count = self.slots.len();
        let names: Vec<String> = (0..count)
            .map(|i| {
                let exe = self.slots[i].exe.clone();
                self.name(&exe)
            })
            .collect();
        for (i, name) in names.iter().enumerate() {
            let base_x = bar.left() + pad + i as f32 * (size + gap) + size / 2.0;
            let mut scale = 1.0;
            if let (true, Some(h)) = (self.settings.magnify, hover) {
                if bar.expand(grow).contains(h) {
                    let d = ((h.x - base_x) / (size * 2.2)).abs();
                    scale += (grow / size) * (1.0 - d.min(1.0)).powf(1.6);
                }
            }
            let s = size * scale;
            let r = Rect::from_min_size(pos2(base_x - s / 2.0, bar.bottom() - pad - s), vec2(s, s));
            let id = ui.scope_id().with(("slot", i));
            let resp = ui
                .interact(r, id, egui::Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let exe = self.slots[i].exe.clone();
            let press = if resp.is_pointer_button_down_on() {
                0.92
            } else {
                1.0
            };
            let ir = Rect::from_center_size(r.center(), r.size() * press);
            match self.icon(&ctx, &exe) {
                Some(t) => {
                    p.image(
                        t.id(),
                        ir,
                        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
                None => {
                    p.rect_filled(ir.shrink(s * 0.08), s * 0.22, Color32::from_rgb(52, 55, 64));
                }
            }
            let slot = &self.slots[i];
            if !slot.windows.is_empty() {
                let active = slot.windows.contains(&front);
                let w = if active { 14.0 } else { 5.0 };
                let dot =
                    Rect::from_center_size(pos2(base_x, bar.bottom() - pad * 0.45), vec2(w, 4.0));
                p.rect_filled(
                    dot,
                    2.0,
                    if active {
                        DOT
                    } else {
                        DOT.gamma_multiply(0.55)
                    },
                );
            }
            if resp.hovered() {
                tip = Some((r, name.clone()));
                rested = Some((i, r));
            }
            if resp.clicked() {
                clicked = Some(i);
            }
            let shown = resp.context_menu(|ui| {
                ui.set_min_width(180.0);
                ui.label(egui::RichText::new(name).strong());
                ui.separator();
                let pinned = self.slots[i].pinned;
                if pinned {
                    if ui
                        .button(tzt_rig::i18n::tr("Unpin from the dock"))
                        .clicked()
                    {
                        self.settings
                            .pinned
                            .retain(|x| !x.eq_ignore_ascii_case(&exe));
                        self.save();
                        ui.close();
                    }
                } else if ui.button(tzt_rig::i18n::tr("Pin to the dock")).clicked() {
                    self.settings.pinned.push(exe.clone());
                    self.save();
                    ui.close();
                }
                if pinned {
                    let at = self
                        .settings
                        .pinned
                        .iter()
                        .position(|x| x.eq_ignore_ascii_case(&exe));
                    if let Some(at) = at {
                        if at > 0 && ui.button(tzt_rig::i18n::tr("Move left")).clicked() {
                            self.settings.pinned.swap(at, at - 1);
                            self.save();
                            ui.close();
                        }
                        if at + 1 < self.settings.pinned.len()
                            && ui.button(tzt_rig::i18n::tr("Move right")).clicked()
                        {
                            self.settings.pinned.swap(at, at + 1);
                            self.save();
                            ui.close();
                        }
                    }
                }
                if ui.button(tzt_rig::i18n::tr("New window")).clicked() {
                    #[cfg(windows)]
                    win::open(&exe);
                    ui.close();
                }
                let wins = self
                    .slots
                    .get(i)
                    .map(|s| s.windows.clone())
                    .unwrap_or_default();
                if !wins.is_empty() && ui.button(tzt_rig::i18n::tr("Close")).clicked() {
                    #[cfg(windows)]
                    for h in wins {
                        win::close(h);
                    }
                    ui.close();
                }
            });
            menu_open |= shown.is_some();
        }
        if menu_open != self.menu_open {
            self.menu_open = menu_open;
            ctx.request_repaint();
        }
        // A program's windows, pictured above its icon while the pointer
        // rests on it. Windows draws the pictures; the dock only says where.
        let mut bring = None;
        let mut keep = false;
        if let Some(pv) = self.preview.as_mut() {
            let at = self
                .slots
                .iter()
                .position(|s| s.exe.eq_ignore_ascii_case(&pv.exe));
            let same = at.is_some_and(|i| self.slots[i].windows == pv.windows);
            // The cards are drawn once the window has grown to hold them.
            if same && !menu_open && full.height() >= win_h - 1.0 {
                let i = at.unwrap_or(0);
                let base_x = bar.left() + pad + i as f32 * (size + gap) + size / 2.0;
                let left = (base_x - cards.x / 2.0)
                    .min(full.right() - 6.0 - cards.x)
                    .max(full.left() + 6.0);
                let all = Rect::from_min_size(
                    pos2(left, full.bottom() - low_h - 6.0 - cards.y),
                    cards,
                );
                let icon = Rect::from_center_size(
                    pos2(base_x, bar.center().y),
                    vec2(size + gap, bar_h + grow * 2.0),
                );
                // Kept while the pointer is on the cards, the icon, or
                // on its way between them.
                keep = hover.is_some_and(|h| {
                    all.expand(8.0).contains(h)
                        || icon.contains(h)
                        || Rect::from_min_max(
                            pos2(all.left().min(icon.left()), all.bottom()),
                            pos2(all.right().max(icon.right()), icon.top().max(all.bottom())),
                        )
                        .contains(h)
                });
                let solid = (pv.opened.elapsed().as_secs_f32() / 0.16).min(1.0);
                let alpha = (solid * 255.0) as u8;
                let plate = Color32::from_rgba_premultiplied(24, 25, 30, 240).gamma_multiply(solid);
                let mut x = all.left();
                for (k, shot) in pv.shots.iter_mut().enumerate() {
                    let card = Rect::from_min_size(
                        pos2(x, all.top()),
                        vec2(shot.size.x + SHOT_PAD * 2.0, all.height()),
                    );
                    x = card.right() + SHOT_GAP;
                    let resp = ui
                        .interact(card, ui.scope_id().with(("shot", k)), egui::Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let lit = resp.hovered();
                    let hole = Rect::from_center_size(
                        pos2(
                            card.center().x,
                            card.top() + SHOT_PAD + SHOT_BOX.y / 2.0,
                        ),
                        shot.size,
                    );
                    // The plate is laid around the picture, never under
                    // it: Windows' picture and this drawing share the
                    // window and neither should cover the other.
                    let fill = if lit {
                        Color32::from_rgba_premultiplied(40, 42, 50, 244).gamma_multiply(solid)
                    } else {
                        plate
                    };
                    let top = Rect::from_min_max(card.min, pos2(card.right(), hole.top()));
                    let bottom = Rect::from_min_max(pos2(card.left(), hole.bottom()), card.max);
                    let round = egui::CornerRadius::same(9);
                    p.rect_filled(
                        top,
                        egui::CornerRadius {
                            sw: 0,
                            se: 0,
                            ..round
                        },
                        fill,
                    );
                    p.rect_filled(
                        bottom,
                        egui::CornerRadius {
                            nw: 0,
                            ne: 0,
                            ..round
                        },
                        fill,
                    );
                    p.rect_filled(
                        Rect::from_min_max(pos2(card.left(), hole.top()), hole.left_bottom()),
                        0.0,
                        fill,
                    );
                    p.rect_filled(
                        Rect::from_min_max(hole.right_top(), pos2(card.right(), hole.bottom())),
                        0.0,
                        fill,
                    );
                    p.rect_stroke(
                        card,
                        round,
                        Stroke::new(1.0, EDGE.gamma_multiply(solid)),
                        egui::StrokeKind::Inside,
                    );
                    let g = p.layout_no_wrap(
                        shorten(&shot.title, (shot.size.x / 7.5) as usize),
                        tzt_rig::fonts::medium(11.5),
                        Color32::from_rgb(236, 238, 244).gamma_multiply(solid),
                    );
                    let clip = p.with_clip_rect(card.shrink(SHOT_PAD * 0.75));
                    clip.galley(
                        pos2(
                            card.center().x - g.size().x / 2.0,
                            card.bottom() - SHOT_TITLE / 2.0 - g.size().y / 2.0 - 2.0,
                        ),
                        g,
                        Color32::WHITE,
                    );
                    let px = [
                        (hole.left() * ppp).round() as i32,
                        (hole.top() * ppp).round() as i32,
                        (hole.right() * ppp).round() as i32,
                        (hole.bottom() * ppp).round() as i32,
                    ];
                    if shot.placed != Some((px, alpha)) {
                        #[cfg(windows)]
                        win::place_thumbnail(shot.thumb, px, alpha);
                        shot.placed = Some((px, alpha));
                    }
                    if resp.clicked() {
                        bring = Some(shot.hwnd);
                    }
                }
                if solid < 1.0 {
                    ctx.request_repaint();
                }
            } else if same && !menu_open {
                // Still growing: wait a frame.
                keep = true;
                ctx.request_repaint();
            }
        }
        if let Some(hwnd) = bring {
            #[cfg(windows)]
            win::bring(hwnd);
            let _ = hwnd;
            keep = false;
            self.rest = None;
        }
        match rested {
            Some((i, _)) if !menu_open && !self.slots[i].windows.is_empty() => {
                let exe = self.slots[i].exe.clone();
                let showing = self
                    .preview
                    .as_ref()
                    .is_some_and(|pv| pv.exe.eq_ignore_ascii_case(&exe));
                if !showing && bring.is_none() {
                    let since = match &self.rest {
                        Some((on, since)) if on.eq_ignore_ascii_case(&exe) => *since,
                        _ => {
                            let now = Instant::now();
                            self.rest = Some((exe, now));
                            now
                        }
                    };
                    // With pictures already up, moving to the next icon
                    // changes them at once.
                    if self.preview.is_some() || since.elapsed() >= REST {
                        self.open_preview(i);
                    } else {
                        ctx.request_repaint_after(REST - since.elapsed());
                    }
                }
            }
            _ => {
                self.rest = None;
                if self.preview.is_some() && !keep {
                    self.preview = None;
                    self.size_sent = None;
                    ctx.request_repaint();
                }
            }
        }
        if self.preview.is_some() {
            tip = None;
        }
        if let Some((r, name)) = tip {
            let font = tzt_rig::fonts::medium(12.5);
            let g = p.layout_no_wrap(name, font, Color32::from_rgb(236, 238, 244));
            let box_r = Rect::from_center_size(
                pos2(r.center().x, r.top() - 16.0),
                g.size() + vec2(18.0, 10.0),
            );
            let box_r = box_r.translate(vec2(
                (full.left() + 2.0 - box_r.left()).max(0.0)
                    + (full.right() - 2.0 - box_r.right()).min(0.0),
                0.0,
            ));
            p.rect_filled(
                box_r,
                7.0,
                Color32::from_rgba_premultiplied(24, 25, 30, 240),
            );
            p.rect_stroke(box_r, 7.0, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside);
            p.galley(box_r.center() - g.size() / 2.0, g, Color32::WHITE);
        }
        if let Some(i) = clicked {
            self.click(i);
            self.last_scan = Instant::now() - Duration::from_secs(1);
        }
        if hover.is_some() {
            ctx.request_repaint();
        }
    }
}

/// A title cut to `most` letters, with an ellipsis when it was longer.
fn shorten(title: &str, most: usize) -> String {
    if title.chars().count() <= most {
        return title.to_owned();
    }
    let mut out: String = title.chars().take(most.saturating_sub(1)).collect();
    out.push('\u{2026}');
    out
}

fn main() -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("VANTA Dock")
        .with_inner_size([400.0, 120.0])
        .with_position([-32000.0, -32000.0])
        .with_decorations(false)
        .with_has_shadow(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_resizable(false)
        .with_transparent(true)
        .with_drag_and_drop(true);
    let wgpu_options = eframe::egui_wgpu::WgpuConfiguration {
        wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
            eframe::egui_wgpu::WgpuSetupCreateNew {
                instance_descriptor: eframe::wgpu::InstanceDescriptor {
                    backends: eframe::wgpu::Backends::DX12,
                    backend_options: eframe::wgpu::BackendOptions {
                        dx12: eframe::wgpu::Dx12BackendOptions {
                            presentation_system: eframe::wgpu::Dx12SwapchainKind::DxgiFromVisual,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                    ..eframe::wgpu::InstanceDescriptor::new_without_display_handle()
                },
                power_preference: eframe::wgpu::PowerPreference::LowPower,
                ..eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle()
            },
        ),
        ..Default::default()
    };
    let options = eframe::NativeOptions {
        viewport,
        wgpu_options,
        ..Default::default()
    };
    eframe::run_native(
        "VANTA Dock",
        options,
        Box::new(|cc| Ok(Box::new(Dock::new(cc)))),
    )
}

#[cfg(test)]
mod tests {
    use tzt_rig::dock_link::DockSettings;

    #[test]
    fn a_picture_keeps_its_windows_shape_inside_the_box() {
        use super::{cards_size, fitted, shorten, SHOT_BOX};
        // A 16:9 window fills the box.
        let wide = fitted((1920, 1080));
        assert!((wide.x - SHOT_BOX.x).abs() < 0.5 && (wide.y - SHOT_BOX.y).abs() < 0.5);
        // A tall one is as high as the box and narrower.
        let tall = fitted((600, 1200));
        assert!((tall.y - SHOT_BOX.y).abs() < 0.5 && tall.x < SHOT_BOX.x);
        // Nothing is ever larger than the box or too small to see, even
        // for sizes no window should have.
        for s in [(0, 0), (1, 5000), (9000, 1), (-4, -4)] {
            let f = fitted(s);
            assert!(f.x >= 64.0 && f.x <= SHOT_BOX.x && f.y >= 36.0 && f.y <= SHOT_BOX.y);
        }
        assert_eq!(cards_size(&[]), eframe::egui::Vec2::ZERO);
        assert!(cards_size(&[wide, tall]).x > wide.x + tall.x);
        assert_eq!(shorten("Notes", 26), "Notes");
        assert_eq!(shorten("abcdefgh", 4).chars().count(), 4);
    }

    #[test]
    fn settings_read_back_with_defaults_for_missing_fields() {
        let s: DockSettings = serde_json::from_str(r#"{"pinned":["C:\\a.exe"]}"#).unwrap();
        assert_eq!(s.pinned, vec!["C:\\a.exe".to_string()]);
        assert!(s.magnify);
        assert!((s.size - 46.0).abs() < f32::EPSILON);
    }
}
