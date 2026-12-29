//! VANTA's icon in the notification area (`01` §8: on `Shell_NotifyIconW`).
//!
//! A hidden top-level window owns it: not a message-only one, as Explorer
//! tells top-level windows when it starts again (`TaskbarCreated`), and the
//! icon is added again then. It is the white mark on a dark taskbar and the
//! black one on a light taskbar (`SystemUsesLightTheme`, followed when
//! Windows' colours change), read from VANTA's icon files at the small-icon
//! size of the screen's scale.
//!
//! It speaks version 4 of the notification icon: its tip ("VANTA") only
//! names it to assistive technology, as Windows shows no tooltip without
//! `NIF_SHOWTIP`; the pointer resting on it asks for VANTA's own card
//! ([`Event::Card`]). A click, or Enter or Space on it, opens the settings
//! window; a right click, or the menu key or Shift+F10 on it, opens the
//! menu where Windows says.
//!
//! The same window hears the app started again (a second `vanta.exe`) and
//! Windows ending the session.
//!
//! `#![allow(unsafe_code)]`: the window and the icon are Win32 calls with
//! no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vanta_ui::tokens::{DANGER, WARN};
use windows::core::{w, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconGetRect, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD,
    NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NIN_POPUPCLOSE, NIN_POPUPOPEN, NIN_SELECT,
    NOTIFYICONDATAW, NOTIFYICONIDENTIFIER, NOTIFYICON_VERSION_4,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconFromResourceEx, CreateIconIndirect, CreateWindowExW, DefWindowProcW, DestroyIcon,
    DestroyWindow, FindWindowW, GetCursorPos, GetIconInfo, GetWindowRect, KillTimer, PostMessageW,
    RegisterClassExW, RegisterWindowMessageW, SetTimer, HICON, ICONINFO, LR_DEFAULTCOLOR,
    PBT_APMRESUMEAUTOMATIC, SM_CXSMICON, WINDOW_EX_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU,
    WM_DESTROY, WM_DISPLAYCHANGE, WM_ENDSESSION, WM_HOTKEY, WM_INPUT, WM_POWERBROADCAST,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WM_TIMECHANGE, WM_TIMER, WNDCLASSEXW, WS_OVERLAPPED,
};

const WHITE: &[u8] = include_bytes!("../../../../assets/brand/tray-white.ico");
const BLACK: &[u8] = include_bytes!("../../../../assets/brand/tray-black.ico");

/// The icon's own number among its window's (one icon).
const ID: u32 = 1;
/// What the icon sends its window.
const CALLBACK: u32 = WM_APP + 1;
/// VANTA was started again.
const SHOW: u32 = WM_APP + 2;
/// The panic-restore hotkey was pressed (`crate::guarded`).
const HIDE: u32 = WM_APP + 3;
/// A reading went past its level (`super::alert_watch`).
const ALERT: u32 = WM_APP + 4;
/// Windows did not take the icon: when it is asked again, and how often at
/// most (a minute and more, for each time may take Windows some seconds).
const RETRY: usize = 1;
const RETRY_AFTER: u32 = 3000;
const TRIES: u8 = 20;
/// The number a shortcut is tried with ([`Tray::free`]): no action's.
const PROBE: i32 = 0x7F00;
/// Enter or Space on the icon (`NIN_SELECT | NINF_KEY`, shellapi.h).
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// What the icon and its window hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Open the settings window: a click on the icon, Enter or Space on it,
    /// or VANTA started again.
    Open,
    /// Open the menu at this point of the screen (physical pixels); by the
    /// keyboard or the pointer.
    Menu { x: i32, y: i32, keyboard: bool },
    /// The pointer rests on the icon (true) or left it.
    Card(bool),
    /// Windows' colours or the screens changed.
    Look,
    /// Windows' clock, its zone or the time's format changed, or the PC
    /// `woke`.
    Time { woke: bool },
    /// Explorer started again, or did not take the icon before: it must be
    /// added again ([`Tray::add`]).
    Again,
    /// Windows ends the session, or VANTA was asked to close.
    Quit,
    /// The panic-restore hotkey: hide every surface (`01` §10).
    Hide,
    /// A shortcut VANTA holds was pressed ([`Tray::hold`]): its number.
    Shortcut(i32),
    /// An alert came from the readings' thread ([`Tray::alerter`]).
    Alert,
}

type Handler = Rc<dyn Fn(Event)>;

thread_local! {
    static HANDLER: RefCell<Option<Handler>> = const { RefCell::new(None) };
    static TASKBAR_CREATED: Cell<u32> = const { Cell::new(0) };
    /// A right button came up on the icon: the menu that follows is the
    /// pointer's.
    static RIGHT_UP: Cell<bool> = const { Cell::new(false) };
    /// Windows does not take the icon the next times ([`refuse`]).
    static REFUSE: Cell<u8> = const { Cell::new(0) };
}

/// As if Windows did not take this thread's icon the next `times`.
#[cfg(test)]
fn refuse(times: u8) {
    REFUSE.set(times);
}

/// Whether Explorer shows a taskbar: without one the icon comes when it
/// does (`TaskbarCreated`).
fn taskbar_there() -> bool {
    // SAFETY: a static name; a plain query.
    unsafe { FindWindowW(w!("Shell_TrayWnd"), None) }.is_ok_and(|h| !h.is_invalid())
}

/// The icon (see the module); taken away when dropped.
pub struct Tray {
    hwnd: HWND,
    icon: Cell<HICON>,
    added: Cell<bool>,
    /// How often in a row Windows did not take it.
    tries: Cell<u8>,
    /// The microphone is muted: the mark has a red dot (`04` S4).
    muted: Cell<bool>,
    /// A recording runs: it has another (`05` C6).
    recording: Cell<bool>,
    /// The microphone is raw though it should go through VANTA: it has one
    /// of the warnings' colour (`06` M1).
    raw: Cell<bool>,
}

impl Tray {
    /// Adds the icon; `on` hears what it says. One a thread.
    pub fn new(on: impl Fn(Event) + 'static) -> Result<Self> {
        HANDLER.with(|h| *h.borrow_mut() = Some(Rc::new(on)));
        // SAFETY: a static name; the class and window belong to this
        // process and thread.
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None)?;
            TASKBAR_CREATED.with(|t| t.set(RegisterWindowMessageW(w!("TaskbarCreated"))));
            let class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: w!("VANTA.Tray"),
                ..Default::default()
            };
            // Registered once a process; a second time fails harmlessly.
            RegisterClassExW(&class);
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("VANTA.Tray"),
                w!("VANTA"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?
        };
        let tray = Self {
            hwnd,
            icon: Cell::new(HICON::default()),
            added: Cell::new(false),
            tries: Cell::new(0),
            muted: Cell::new(false),
            recording: Cell::new(false),
            raw: Cell::new(false),
        };
        // Without Explorer (yet) there is no notification area: the icon
        // comes when it starts (`TaskbarCreated`).
        let _ = tray.add();
        Ok(tray)
    }

    /// Its window: a second launch posts to it ([`Tray::poster`]).
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// Tells this thread, from any, that VANTA was started again.
    pub fn poster(&self) -> impl Fn() + Send + 'static {
        self.post(SHOW)
    }

    /// Tells this thread, from any, that VANTA is to end (the installer
    /// asks).
    pub fn closer(&self) -> impl Fn() + Send + 'static {
        self.post(WM_CLOSE)
    }

    /// Tells this thread, from any, that the panic-restore hotkey was
    /// pressed.
    pub fn hider(&self) -> impl Fn() + Send + Sync + 'static {
        self.post(HIDE)
    }

    /// Tells this thread, from any, that an alert came.
    pub fn alerter(&self) -> impl Fn() + Send + Sync + 'static {
        self.post(ALERT)
    }

    /// Holds the shortcut `chord` for VANTA, whatever window is in front
    /// (`RegisterHotKey`, not a hook: no input passes through VANTA); its
    /// presses come as [`Event::Shortcut`] with `id`. A key alone or a
    /// mouse button, which hotkeys cannot hold, is heard instead
    /// ([`super::heard`]). None: let go of it. False when Windows refuses it
    /// (another program holds it).
    pub fn hold(&self, id: i32, chord: Option<vanta_core::shortcut::Shortcut>) -> bool {
        // SAFETY: a window of this thread; an id it may not hold is let go
        // of harmlessly.
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), id);
        }
        let heard = chord.filter(|c| !c.is_hotkey());
        super::heard::hold(self.hwnd, id, heard);
        match chord {
            Some(c) if c.is_hotkey() => register(self.hwnd, id, c),
            _ => true,
        }
    }

    /// Whether `chord` is free for VANTA to hold: tried, and let go of.
    /// One VANTA holds already is not.
    pub fn free(&self, chord: vanta_core::shortcut::Shortcut) -> bool {
        if !chord.is_hotkey() {
            return true;
        }
        let free = register(self.hwnd, PROBE, chord);
        // SAFETY: the window's own number, held or not.
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), PROBE);
        }
        free
    }

    fn post(&self, msg: u32) -> impl Fn() + Send + Sync + 'static {
        let hwnd = self.hwnd.0 as isize;
        move || {
            // SAFETY: posting to a window that may be gone fails harmlessly.
            unsafe {
                let _ = PostMessageW(Some(HWND(hwnd as *mut _)), msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Adds the icon (again, when Explorer started again). An Explorer that
    /// is busy, as at sign-in, does not answer in time: it is asked again a
    /// while later.
    pub fn add(&self) -> Result<()> {
        let added = self.try_add();
        self.added.set(added.is_ok());
        let tries = self.tries.get() + 1;
        let again = added.is_err() && tries < TRIES && taskbar_there();
        self.tries.set(if again { tries } else { 0 });
        if again {
            // SAFETY: a timer of the window this made, once.
            unsafe {
                SetTimer(Some(self.hwnd), RETRY, RETRY_AFTER, None);
            }
        }
        added
    }

    fn try_add(&self) -> Result<()> {
        if REFUSE.get() > 0 {
            REFUSE.set(REFUSE.get() - 1);
            return Err(windows::Win32::Foundation::E_FAIL.into());
        }
        // Explorer may still have it (a theme change sends
        // `TaskbarCreated` too): it goes first. Its picture is made after
        // that wait, in which another colour may have been asked for.
        // SAFETY: the data lives through the call.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
        }
        let mut data = self.data();
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = CALLBACK;
        data.hIcon = self.make_icon();
        // SAFETY: `data` lives through the calls.
        unsafe {
            Shell_NotifyIconW(NIM_ADD, &data).ok()?;
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &data).ok()
        }
    }

    /// Shows the mark for the taskbar's colours and the screen's scale now
    /// (adds the icon, when it is not there).
    pub fn restyle(&self) -> Result<()> {
        if !self.added.get() {
            return self.add();
        }
        let mut data = self.data();
        data.uFlags = NIF_ICON | NIF_TIP;
        data.hIcon = self.make_icon();
        // SAFETY: `data` lives through the call.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.ok()
    }

    /// Shows the microphone muted, or not: a red dot on the mark (`04`
    /// S4: "tray and overlay show the muted state").
    pub fn set_muted(&self, muted: bool) -> Result<()> {
        if self.muted.replace(muted) == muted {
            return Ok(());
        }
        self.restyle()
    }

    /// Shows that a recording runs, or not: a red dot on the mark, and its
    /// tooltip says so (`05` C6).
    pub fn set_recording(&self, recording: bool) -> Result<()> {
        if self.recording.replace(recording) == recording {
            return Ok(());
        }
        self.restyle()
    }

    /// Shows that Windows leaves VANTA out of the microphone's sound, or not
    /// (`06` M1: "never a silent failure").
    pub fn set_raw(&self, raw: bool) -> Result<()> {
        if self.raw.replace(raw) == raw {
            return Ok(());
        }
        self.restyle()
    }

    /// Takes the icon away (it comes back with [`Tray::add`]).
    pub fn remove(&self) {
        // SAFETY: this window's own timer, set or not.
        unsafe {
            let _ = KillTimer(Some(self.hwnd), RETRY);
        }
        if self.added.replace(false) {
            // SAFETY: `data` lives through the call.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &self.data());
            }
        }
    }

    /// Where the icon is on the screen (physical pixels), the pointer resting
    /// on it.
    pub fn rect(&self) -> Option<RECT> {
        let id = NOTIFYICONIDENTIFIER {
            cbSize: std::mem::size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            ..Default::default()
        };
        // SAFETY: `id` lives through the call.
        let said = unsafe { Shell_NotifyIconGetRect(&id) }.ok()?;
        let mut at = POINT::default();
        let mut taskbar = RECT::default();
        // SAFETY: questions about the pointer and Windows' taskbar, which may
        // be gone; out pointers.
        let known = unsafe {
            GetCursorPos(&mut at).is_ok()
                && FindWindowW(w!("Shell_TrayWnd"), None)
                    .and_then(|h| GetWindowRect(h, &mut taskbar))
                    .is_ok()
        };
        Some(if known {
            pointed(said, taskbar, at)
        } else {
            said
        })
    }

    fn data(&self) -> NOTIFYICONDATAW {
        let mut data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: ID,
            ..Default::default()
        };
        let mut tip = "VANTA".to_owned();
        if self.recording.get() {
            tip = format!("{tip}\n{}", crate::i18n::tr("Now recording"));
        }
        for (slot, c) in data.szTip.iter_mut().zip(tip.encode_utf16()) {
            *slot = c;
        }
        data
    }

    /// The mark for the taskbar's colours at the small-icon size; the one
    /// before is destroyed.
    fn make_icon(&self) -> HICON {
        let file = if light_taskbar() { BLACK } else { WHITE };
        // SAFETY: plain queries.
        let size = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) };
        let icon = pick(file, size.max(1) as u32)
            .and_then(|image| {
                // SAFETY: `image` is one picture of the icon file.
                unsafe {
                    CreateIconFromResourceEx(image, true, 0x0003_0000, size, size, LR_DEFAULTCOLOR)
                }
                .ok()
            })
            .unwrap_or_default();
        let dots = [
            (Badge::Muted, self.muted.get()),
            (Badge::Recording, self.recording.get()),
            (Badge::Raw, self.raw.get()),
        ];
        let icon = dots.into_iter().filter(|d| d.1).fold(icon, |icon, (d, _)| {
            Some(icon)
                .filter(|i| !i.is_invalid())
                .and_then(|i| badged(i, size, d))
                .unwrap_or(icon)
        });
        let old = self.icon.replace(icon);
        if !old.is_invalid() {
            // SAFETY: an icon this made, which Explorer copied.
            unsafe {
                let _ = DestroyIcon(old);
            }
        }
        icon
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.remove();
        // SAFETY: the icon and the window this made.
        unsafe {
            let icon = self.icon.get();
            if !icon.is_invalid() {
                let _ = DestroyIcon(icon);
            }
            let _ = DestroyWindow(self.hwnd);
        }
        // Gone already when the thread ends first.
        let _ = HANDLER.try_with(|h| h.borrow_mut().take());
    }
}

/// Where the icon is that Windows says is at `said`, the pointer resting on
/// it `at`. Where Windows runs from right to left it says a place in the
/// taskbar mirrored, and one among the hidden icons as it is (Windows 11
/// 26H2): of the two the one nearer to the pointer is the icon's.
fn pointed(said: RECT, taskbar: RECT, at: POINT) -> RECT {
    let both = taskbar.left + taskbar.right;
    let mirrored = RECT {
        left: both - said.right,
        right: both - said.left,
        ..said
    };
    let away = |r: &RECT| (r.left - at.x).max(at.x - r.right).max(0);
    if away(&mirrored) < away(&said) {
        mirrored
    } else {
        said
    }
}

/// What a dot on the mark says, and where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    /// The microphone is muted: at the foot, where Windows has its badges.
    Muted,
    /// A recording runs: at the head, for both may be so.
    Recording,
    /// Windows leaves VANTA out of the microphone's sound: at the foot's
    /// other side.
    Raw,
}

/// The badge's radius, a share of the icon's side: Windows' own badges
/// on its taskbar's icons are about as large.
const BADGE: f32 = 0.22;

/// A dot in the corner of `what` on `px`, the BGRA pixels (straight alpha) of
/// a `size` pixel square, smoothed at its edge: of `02`'s danger colour, a
/// warning of its own.
pub fn badge(px: &mut [u8], size: usize, what: Badge) {
    let r = size as f32 * BADGE;
    let far = size as f32 - r;
    let (dot, cx, cy) = match what {
        Badge::Muted => (DANGER, far, far),
        Badge::Recording => (DANGER, far, r),
        Badge::Raw => (WARN, r, far),
    };
    let colour = [dot.b, dot.g, dot.r];
    for y in 0..size {
        for x in 0..size {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            let cover = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            if cover <= 0.0 {
                continue;
            }
            let i = (y * size + x) * 4;
            let Some(p) = px.get_mut(i..i + 4) else {
                continue;
            };
            let under = f32::from(p[3]) / 255.0;
            let a = cover + under * (1.0 - cover);
            for (k, v) in colour.into_iter().enumerate() {
                let was = f32::from(p[k]) / 255.0;
                let now = (v * cover + was * under * (1.0 - cover)) / a.max(f32::EPSILON);
                p[k] = (now * 255.0).round().clamp(0.0, 255.0) as u8;
            }
            p[3] = (a * 255.0).round() as u8;
        }
    }
}

/// `icon` with [`badge`], `size` pixels square; `icon` is destroyed when
/// it is made.
fn badged(icon: HICON, size: i32, what: Badge) -> Option<HICON> {
    let n = usize::try_from(size).ok()?;
    // SAFETY: GDI calls on bitmaps and a DC this makes and deletes; the
    // pixels are read into and copied from buffers of the bitmap's size.
    unsafe {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let dc = CreateCompatibleDC(None);
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut px = vec![0u8; n * n * 4];
        let read = GetDIBits(
            dc,
            info.hbmColor,
            0,
            size as u32,
            Some(px.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let mut made = None;
        if read == size {
            badge(&mut px, n, what);
            let mut bits = std::ptr::null_mut();
            if let Ok(out) = CreateDIBSection(Some(dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
                if !bits.is_null() {
                    std::ptr::copy_nonoverlapping(px.as_ptr(), bits.cast::<u8>(), px.len());
                    let with = ICONINFO {
                        fIcon: true.into(),
                        xHotspot: 0,
                        yHotspot: 0,
                        hbmMask: info.hbmMask,
                        hbmColor: out,
                    };
                    made = CreateIconIndirect(&with).ok();
                }
                let _ = DeleteObject(out.into());
            }
        }
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        let _ = DeleteDC(dc);
        if made.is_some() {
            let _ = DestroyIcon(icon);
        }
        made
    }
}

/// The taskbar is light (Windows' mode, not the apps').
fn light_taskbar() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
        .is_ok_and(|v| v != 0)
}

/// The picture of an icon file (`.ico`) for `size` pixels: the smallest as
/// big or bigger, else the biggest. Its bytes, as `CreateIconFromResourceEx`
/// takes them (a PNG or a bitmap without its file header).
pub fn pick(file: &[u8], size: u32) -> Option<&[u8]> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    if u16_at(0)? != 0 || u16_at(2)? != 1 {
        return None;
    }
    let count = usize::from(u16_at(4)?);
    let mut best: Option<(u32, usize, usize)> = None;
    for i in 0..count {
        let at = 6 + 16 * i;
        let width = match *file.get(at)? {
            0 => 256,
            w => u32::from(w),
        };
        let len = u32_at(at + 8)? as usize;
        let offset = u32_at(at + 12)? as usize;
        file.get(offset..offset.checked_add(len)?)?;
        let better = match best {
            None => true,
            Some((b, _, _)) => {
                if b >= size {
                    width >= size && width < b
                } else {
                    width > b
                }
            }
        };
        if better {
            best = Some((width, offset, len));
        }
    }
    let (_, offset, len) = best?;
    file.get(offset..offset + len)
}

/// `RegisterHotKey` for `chord` at `hwnd` as `id`; false when refused.
fn register(hwnd: HWND, id: i32, chord: vanta_core::shortcut::Shortcut) -> bool {
    let mut mods: HOT_KEY_MODIFIERS = MOD_NOREPEAT;
    for (on, flag) in [
        (chord.mods.ctrl, MOD_CONTROL),
        (chord.mods.alt, MOD_ALT),
        (chord.mods.shift, MOD_SHIFT),
        (chord.mods.win, MOD_WIN),
    ] {
        if on {
            mods |= flag;
        }
    }
    // SAFETY: a window of this thread.
    unsafe { RegisterHotKey(Some(hwnd), id, mods, chord.vk) }.is_ok()
}

/// Hands `event` to the app.
fn hand(event: Event) {
    let handler = HANDLER.with(|h| h.borrow().clone());
    if let Some(h) = handler {
        h(event);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let event = match msg {
        CALLBACK => {
            let what = (lparam.0 as u32) & 0xFFFF;
            // Version 4: where, in screen pixels, in wParam.
            let x = i32::from(wparam.0 as u16 as i16);
            let y = i32::from((wparam.0 >> 16) as u16 as i16);
            match what {
                NIN_SELECT | NIN_KEYSELECT => Some(Event::Open),
                WM_RBUTTONUP => {
                    RIGHT_UP.with(|r| r.set(true));
                    None
                }
                WM_CONTEXTMENU => Some(Event::Menu {
                    x,
                    y,
                    keyboard: !RIGHT_UP.with(|r| r.replace(false)),
                }),
                NIN_POPUPOPEN => Some(Event::Card(true)),
                NIN_POPUPCLOSE => Some(Event::Card(false)),
                _ => None,
            }
        }
        SHOW => Some(Event::Open),
        HIDE => Some(Event::Hide),
        ALERT => Some(Event::Alert),
        WM_HOTKEY => Some(Event::Shortcut(wparam.0 as i32)),
        WM_INPUT => super::heard::input(lparam).map(Event::Shortcut),
        WM_SETTINGCHANGE if super::clock::regional(lparam.0) => {
            hand(Event::Time { woke: false });
            Some(Event::Look)
        }
        WM_SETTINGCHANGE | WM_DISPLAYCHANGE => Some(Event::Look),
        WM_TIMECHANGE => Some(Event::Time { woke: false }),
        WM_POWERBROADCAST if wparam.0 == PBT_APMRESUMEAUTOMATIC as usize => {
            Some(Event::Time { woke: true })
        }
        WM_ENDSESSION if wparam.0 != 0 => Some(Event::Quit),
        WM_CLOSE => Some(Event::Quit),
        WM_TIMER if wparam.0 == RETRY => {
            // SAFETY: this window's own timer: once.
            unsafe {
                let _ = KillTimer(Some(hwnd), RETRY);
            }
            Some(Event::Again)
        }
        WM_DESTROY => None,
        m if m != 0 && m == TASKBAR_CREATED.with(Cell::get) => Some(Event::Again),
        _ => None,
    };
    if let Some(event) = event {
        hand(event);
        if matches!(msg, WM_CLOSE | CALLBACK | SHOW | HIDE | ALERT | WM_HOTKEY) {
            return LRESULT(0);
        }
    }
    // SAFETY: the default for what this does not handle.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card is beside the icon on a Windows that runs from right to left
    /// too, which says the icon's place as if it ran the other way.
    #[test]
    fn the_icon_is_where_the_pointer_is() {
        let place = |left, right| RECT {
            left,
            top: 1020,
            right,
            bottom: 1080,
        };
        let taskbar = place(0, 1920);
        let (icon, said) = (place(300, 340), place(1580, 1620));
        let on = POINT { x: 315, y: 1050 };
        assert_eq!(pointed(said, taskbar, on), icon);
        // Said as it is, it stays: from left to right, and among the hidden
        // icons.
        let hidden = RECT {
            left: 226,
            top: 953,
            right: 266,
            bottom: 993,
        };
        for (x, y, right) in [(1600, 1050, said), (246, 973, hidden)] {
            assert_eq!(pointed(right, taskbar, POINT { x, y }), right);
        }
    }

    #[test]
    fn the_icon_files_have_each_small_size() {
        for file in [WHITE, BLACK] {
            for size in [16, 20, 24, 32, 40, 48, 64] {
                let image = pick(file, size).expect("a picture");
                assert!(!image.is_empty());
            }
        }
    }

    /// A file of three pictures, 16, 32 and 256 wide, each a byte long.
    fn three() -> Vec<u8> {
        let mut file = vec![0, 0, 1, 0, 3, 0];
        let data_at = 6 + 3 * 16;
        for (i, w) in [16u8, 32, 0].iter().enumerate() {
            let mut e = vec![*w, *w, 0, 0, 1, 0, 32, 0];
            e.extend_from_slice(&1u32.to_le_bytes());
            e.extend_from_slice(&((data_at + i) as u32).to_le_bytes());
            file.extend(e);
        }
        file.extend([16, 32, 255]);
        file
    }

    /// Signing in, Explorer may be too busy to take the icon: it is asked
    /// for again by itself, as often as it takes.
    #[test]
    fn an_icon_windows_did_not_take_is_asked_for_again() {
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, MSG, PM_REMOVE,
        };
        if !taskbar_there() {
            eprintln!("no Windows taskbar here: no icons");
            return;
        }
        // Never taken here: his notification area is left alone.
        refuse(u8::MAX);
        let heard = Rc::new(Cell::new(0));
        let tray = {
            let heard = Rc::clone(&heard);
            Tray::new(move |e| {
                if e == Event::Again {
                    heard.set(heard.get() + 1);
                }
            })
            .unwrap()
        };
        for time in 1..=2 {
            assert!(!tray.added.get());
            let began = std::time::Instant::now();
            while heard.get() < time {
                assert!(began.elapsed().as_secs() < 10, "not asked for again");
                let mut msg = MSG::default();
                // SAFETY: this thread's own messages.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            // As the app does.
            assert!(tray.add().is_err());
        }
        // Not for ever.
        for _ in 0..TRIES {
            let _ = tray.add();
        }
        assert_eq!(tray.tries.get(), 3, "counted from the start again");
        // Taken away, it is not asked for behind the app's back.
        let before = heard.get();
        tray.remove();
        let until = std::time::Instant::now() + std::time::Duration::from_millis(3500);
        while std::time::Instant::now() < until {
            let mut msg = MSG::default();
            // SAFETY: this thread's own messages.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(heard.get(), before);
    }

    #[test]
    fn the_smallest_as_big_or_the_biggest() {
        let file = three();
        assert_eq!(pick(&file, 16), Some(&[16u8][..]));
        assert_eq!(pick(&file, 20), Some(&[32u8][..]));
        assert_eq!(pick(&file, 32), Some(&[32u8][..]));
        assert_eq!(pick(&file, 40), Some(&[255u8][..]));
        assert_eq!(pick(&file, 512), Some(&[255u8][..]));
    }

    #[test]
    fn a_broken_file_has_no_picture() {
        assert_eq!(pick(&[], 16), None);
        assert_eq!(pick(b"not an icon file", 16), None);
        let mut file = three();
        // The second picture cut off.
        file.truncate(55);
        assert_eq!(pick(&file, 16), None);
    }

    #[test]
    fn the_muted_badge_is_a_danger_dot_at_the_lower_right() {
        let size = 32;
        // The mark: opaque white on the left half, clear on the right.
        let mut px = vec![0u8; size * size * 4];
        for y in 0..size {
            for x in 0..size / 2 {
                px[(y * size + x) * 4..][..4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let before = px.clone();
        badge(&mut px, size, Badge::Muted);
        let at = |x: usize, y: usize| &px[(y * size + x) * 4..][..4];
        let dot = vanta_ui::tokens::DANGER;
        let bgr = [dot.b, dot.g, dot.r].map(|v| (v * 255.0).round() as u8);
        // Its middle is the danger colour, opaque.
        let c = size - (size as f32 * BADGE) as usize;
        assert_eq!(at(c, c)[..3], bgr);
        assert_eq!(at(c, c)[3], 255);
        // It reaches the right and bottom edges.
        assert!(at(size - 1, c)[3] > 0 && at(c, size - 1)[3] > 0);
        // The rest of the mark is as it was.
        assert_eq!(at(0, 0), &before[..4]);
        assert_eq!(at(size - 1, 0), &before[(size - 1) * 4..][..4]);
        assert_eq!(at(0, size - 1), &before[((size - 1) * size) * 4..][..4]);
        // Its edge is smoothed: some pixels only partly covered.
        assert!(px.chunks(4).any(|p| p[3] > 0 && p[3] < 255));
        // A recording's is over it, and both are seen.
        badge(&mut px, size, Badge::Recording);
        let at = |x: usize, y: usize| &px[(y * size + x) * 4..][..4];
        for y in [size - 1 - c, c] {
            assert_eq!((&at(c, y)[..3], at(c, y)[3]), (&bgr[..], 255));
        }
        assert_eq!(at(c, size / 2)[3], 0);
        // A raw microphone's is at the other side, in the warnings' colour.
        badge(&mut px, size, Badge::Raw);
        let at = |x: usize, y: usize| &px[(y * size + x) * 4..][..4];
        let warn = [WARN.b, WARN.g, WARN.r].map(|v| (v * 255.0).round() as u8);
        assert_eq!(at(size - 1 - c, c)[..3], warn);
        assert_eq!(at(c, c)[..3], bgr);
    }
}
