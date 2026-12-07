//! System tray icon, menu, and tray-command channel, plus small panel-label
//! helpers. Extracted from `main.rs`.

use crate::capture_link::Mark;
use crate::menu_icons;
use eframe::egui;
use std::sync::mpsc;
use tray_icon::{
    menu::{CheckMenuItem, IconMenuItem, Menu, MenuId, PredefinedMenuItem, Submenu},
    Icon, TrayIconBuilder,
};
use tzt_core::readings;

/// Commands sent from the tray-polling thread to the UI thread.
#[derive(Debug, PartialEq, Eq)]
pub enum TrayCmd {
    OpenSettings,
    OpenAbout,
    OpenStatus,
    OpenUpdater,
    OpenDocs,
    OpenHistory,
    OpenControlCenter,
    ToggleRecording,
    /// The instant replay's row: opens the Capture page.
    OpenCapture,
    ToggleOverlay,
    ToggleOverlayLock,
    /// Mute or unmute the microphone (#425).
    ToggleMicMute,
    /// The master switch of every notification.
    ToggleNotifications,
    /// Set the displayed GPU; `None` = automatic (highest VRAM).
    SelectGpu(Option<String>),
}

/// Menu-id prefix of the GPU submenu rows. Ids are derived from the choice
/// itself (not generated), so the tray-polling thread can decode a click with
/// [`gpu_choice_from_menu_id`] without sharing the (non-`Send`) menu items.
const GPU_ID_AUTO: &str = "gpu:auto";
const GPU_ID_PREFIX: &str = "gpu:name:";

fn gpu_menu_id(name: Option<&str>) -> MenuId {
    match name {
        None => MenuId::new(GPU_ID_AUTO),
        Some(n) => MenuId::new(format!("{GPU_ID_PREFIX}{n}")),
    }
}

/// Decodes a GPU submenu click: `Some(None)` = Automatic, `Some(Some(name))`
/// = that adapter, `None` = not a GPU submenu row.
pub fn gpu_choice_from_menu_id(id: &MenuId) -> Option<Option<String>> {
    let id = id.as_ref();
    if id == GPU_ID_AUTO {
        Some(None)
    } else {
        id.strip_prefix(GPU_ID_PREFIX)
            .map(|name| Some(name.to_string()))
    }
}

/// Index of the listed adapter matching `preferred` (`Settings.preferred_gpu`),
/// or `None` for Automatic — when unset or matching no listed adapter. Uses
/// the same spelling-tolerant matching as the poll loop's GPU selection
/// (exact normalized name first), so the tick agrees with what's displayed.
pub fn selected_gpu_index(names: &[String], preferred: Option<&str>) -> Option<usize> {
    let pref = preferred?;
    let pref_norm = readings::normalize_gpu_name(pref);
    names
        .iter()
        .position(|n| readings::normalize_gpu_name(n) == pref_norm)
        .or_else(|| {
            names
                .iter()
                .position(|n| readings::gpu_names_match(n, pref))
        })
}

/// The tray "GPU" submenu: an "Automatic" row plus one check row per adapter.
/// Rows are check items so the current choice shows as a tick. Starts empty
/// (and disabled): adapter detection can take a while (WMI, or a PowerShell
/// fallback), so it runs on a background thread and [`GpuMenu::poll`] fills
/// the rows in once it reports back — startup never waits on it.
pub struct GpuMenu {
    submenu: Submenu,
    auto_item: CheckMenuItem,
    /// `(adapter name, row)` in menu order.
    items: Vec<(String, CheckMenuItem)>,
    names_rx: Option<mpsc::Receiver<Vec<String>>>,
}

impl GpuMenu {
    /// Adapter names listed in the submenu, in menu order (empty until
    /// detection has finished).
    pub fn names(&self) -> Vec<String> {
        self.items.iter().map(|(n, _)| n.clone()).collect()
    }

    /// Fills the rows in once background detection reports back. Returns the
    /// detected names on the call that populated the menu, `None` otherwise.
    pub fn poll(&mut self, preferred: Option<&str>) -> Option<Vec<String>> {
        let names = match self.names_rx.as_ref()?.try_recv() {
            Ok(names) => names,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        self.names_rx = None;
        let _ = self.submenu.append(&PredefinedMenuItem::separator());
        for name in &names {
            let item = CheckMenuItem::with_id(gpu_menu_id(Some(name)), name, true, false, None);
            let _ = self.submenu.append(&item);
            self.items.push((name.clone(), item));
        }
        // A single adapter leaves nothing to choose between.
        self.submenu.set_enabled(names.len() > 1);
        self.set_selected(preferred);
        Some(names)
    }

    /// Ticks the row matching `preferred`, or "Automatic" (see
    /// [`selected_gpu_index`]).
    pub fn set_selected(&self, preferred: Option<&str>) {
        let selected = selected_gpu_index(&self.names(), preferred);
        self.auto_item.set_checked(selected.is_none());
        for (i, (_, item)) in self.items.iter().enumerate() {
            item.set_checked(Some(i) == selected);
        }
    }
}

pub struct Tray {
    icon: tray_icon::TrayIcon,
    pub settings_id: tray_icon::menu::MenuId,
    pub about_id: tray_icon::menu::MenuId,
    pub status_id: tray_icon::menu::MenuId,
    pub updater_id: tray_icon::menu::MenuId,
    pub docs_id: tray_icon::menu::MenuId,
    pub history_id: tray_icon::menu::MenuId,
    pub control_id: tray_icon::menu::MenuId,
    pub quit_id: tray_icon::menu::MenuId,
    pub recording_id: tray_icon::menu::MenuId,
    pub replay_id: tray_icon::menu::MenuId,
    pub overlay_id: tray_icon::menu::MenuId,
    pub overlay_lock_id: tray_icon::menu::MenuId,
    pub mic_id: tray_icon::menu::MenuId,
    pub notifications_id: tray_icon::menu::MenuId,
    pub gpu_menu: GpuMenu,
    recording_item: IconMenuItem,
    /// What the instant replay is doing ([`Tray::set_replay`]).
    replay_item: IconMenuItem,
    replay: std::cell::Cell<Mark>,
    /// The session recording's red dot is on the icon.
    recording_dot: std::cell::Cell<bool>,
    overlay_lock_item: IconMenuItem,
    /// "Mute/Unmute Microphone", or "No microphone" greyed out
    /// ([`Tray::set_microphone`], #425).
    mic_item: IconMenuItem,
    /// "Turn Notifications Off/On": the master switch
    /// ([Tray::set_notifications]).
    notifications_item: IconMenuItem,
}

fn notifications_label(on: bool) -> &'static str {
    if on {
        crate::i18n::tr("Turn Notifications Off")
    } else {
        crate::i18n::tr("Turn Notifications On")
    }
}

fn replay_label(mark: Mark) -> &'static str {
    crate::i18n::tr(match mark {
        Mark::Off => "Instant replay: off",
        Mark::Waiting => "Instant replay: waiting for a game",
        Mark::Capturing => "Instant replay: capturing the screen",
        Mark::Paused => "Instant replay: paused",
    })
}

fn load_tray_icon() -> Icon {
    let bytes = include_bytes!("../../assets/tray.png");
    let img = image::load_from_memory(bytes).expect("tray.png").to_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).expect("tray icon rgba")
}

/// Draws the "the screen is being captured" mark onto a tray picture: a
/// green dot in the bottom corner with a dark rim, so it reads on a light
/// and on a dark taskbar. `rgba` is `w`×`h`, straight alpha.
pub fn draw_capture_mark(rgba: &mut [u8], w: u32, h: u32) {
    let r = w.min(h) as f32 * 0.24;
    let rim = (r * 0.28).max(1.0);
    let (cx, cy) = (w as f32 - r - 0.5, h as f32 - r - 0.5);
    for y in 0..h {
        for x in 0..w {
            let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
            // Coverage of the whole mark, and of the dot inside its rim.
            let whole = (r - d + 0.5).clamp(0.0, 1.0);
            if whole <= 0.0 {
                continue;
            }
            let dot = (r - rim - d + 0.5).clamp(0.0, 1.0);
            let color = [
                52.0 * dot + 18.0 * (1.0 - dot),
                199.0 * dot + 18.0 * (1.0 - dot),
                89.0 * dot + 20.0 * (1.0 - dot),
            ];
            let i = ((y * w + x) * 4) as usize;
            let under = f32::from(rgba[i + 3]) / 255.0;
            for c in 0..3 {
                let below = f32::from(rgba[i + c]) * under;
                rgba[i + c] = (color[c] * whole + below * (1.0 - whole)).round() as u8;
            }
            rgba[i + 3] = ((whole + under * (1.0 - whole)) * 255.0).round() as u8;
        }
    }
}

/// The app icon as egui IconData, for the title bar and taskbar of the
/// dialog windows (the same picture as the .exe's). Read once and the
/// same one handed out after: a window is built anew each frame, and egui
/// gives a window its icon again whenever it is handed a different one
/// (which makes Windows redraw its taskbar button and tell every program
/// that listens).
pub fn load_app_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    std::sync::Arc::clone(ICON.get_or_init(|| {
        let bytes = include_bytes!("../../assets/icon-256.png");
        let img = image::load_from_memory(bytes)
            .expect("icon-256.png")
            .to_rgba8();
        let (w, h) = img.dimensions();
        std::sync::Arc::new(egui::IconData {
            rgba: img.into_raw(),
            width: w,
            height: h,
        })
    }))
}

#[cfg(test)]
mod icon_tests {
    #[test]
    fn the_app_icon_is_read_once_and_the_same_one_is_handed_out() {
        let first = super::load_app_icon();
        assert!(std::sync::Arc::ptr_eq(&first, &super::load_app_icon()));
        assert_eq!((first.width, first.height), (256, 256));
    }
}

pub fn build_tray(
    logging_enabled: bool,
    overlay_locked: bool,
    notifications: bool,
    gpu_names_rx: mpsc::Receiver<Vec<String>>,
) -> Tray {
    let recording_label = if logging_enabled {
        crate::i18n::tr("Stop Recording")
    } else {
        crate::i18n::tr("Start Recording")
    };
    let recording_icon = if logging_enabled {
        menu_icons::record_dot(255)
    } else {
        menu_icons::record_start()
    };
    let recording_item = IconMenuItem::new(recording_label, true, Some(recording_icon), None);
    let replay_item = IconMenuItem::new(
        replay_label(Mark::Off),
        true,
        Some(menu_icons::replay(Mark::Off)),
        None,
    );
    let overlay_item = IconMenuItem::new(
        crate::i18n::tr("Toggle Overlay Mode"),
        true,
        Some(menu_icons::overlay()),
        None,
    );
    let overlay_lock_label = if overlay_locked {
        crate::i18n::tr("Unlock Overlay")
    } else {
        crate::i18n::tr("Lock Overlay")
    };
    let overlay_lock_item = IconMenuItem::new(
        overlay_lock_label,
        true,
        Some(menu_icons::lock(overlay_locked)),
        None,
    );
    let settings_item = IconMenuItem::new(
        crate::i18n::tr("Settings"),
        true,
        Some(menu_icons::settings()),
        None,
    );
    let about_item = IconMenuItem::new(
        crate::i18n::tr("About"),
        true,
        Some(menu_icons::about()),
        None,
    );
    let status_item = IconMenuItem::new(
        crate::i18n::tr("Status"),
        true,
        Some(menu_icons::status()),
        None,
    );
    let history_item = IconMenuItem::new(
        crate::i18n::tr("Session History"),
        true,
        Some(menu_icons::history()),
        None,
    );
    let control_item = IconMenuItem::new(
        crate::i18n::tr("Control Center…"),
        true,
        Some(menu_icons::control_center()),
        None,
    );
    let updater_item = IconMenuItem::new(
        crate::i18n::tr("Check for Updates"),
        true,
        Some(menu_icons::updater()),
        None,
    );
    let docs_item = IconMenuItem::new(
        crate::i18n::tr("Help / Docs"),
        true,
        Some(menu_icons::docs()),
        None,
    );
    // Greyed out until the first tick says whether Windows has a microphone.
    let mic_item = IconMenuItem::new(
        crate::i18n::tr("No microphone"),
        false,
        Some(menu_icons::microphone(None)),
        None,
    );
    let notifications_item = IconMenuItem::new(
        notifications_label(notifications),
        true,
        Some(menu_icons::bell(notifications)),
        None,
    );
    let quit_item = IconMenuItem::new(
        crate::i18n::tr("Quit"),
        true,
        Some(menu_icons::quit()),
        None,
    );

    // GPU submenu — the only way to pick the displayed GPU in modes where the
    // dashboard can't be clicked (Desktop Wallpaper). Adapter rows are added
    // later by `GpuMenu::poll`.
    let gpu_menu = GpuMenu {
        submenu: Submenu::new("GPU", false),
        auto_item: CheckMenuItem::with_id(
            gpu_menu_id(None),
            crate::i18n::tr("Automatic (most VRAM)"),
            true,
            true,
            None,
        ),
        items: Vec::new(),
        names_rx: Some(gpu_names_rx),
    };
    let _ = gpu_menu.submenu.append(&gpu_menu.auto_item);

    let recording_id = recording_item.id().clone();
    let replay_id = replay_item.id().clone();
    let overlay_id = overlay_item.id().clone();
    let overlay_lock_id = overlay_lock_item.id().clone();
    let settings_id = settings_item.id().clone();
    let about_id = about_item.id().clone();
    let status_id = status_item.id().clone();
    let history_id = history_item.id().clone();
    let control_id = control_item.id().clone();
    let updater_id = updater_item.id().clone();
    let docs_id = docs_item.id().clone();
    let quit_id = quit_item.id().clone();
    let mic_id = mic_item.id().clone();
    let notifications_id = notifications_item.id().clone();

    let menu = Menu::new();
    let _ = menu.append(&overlay_item);
    let _ = menu.append(&overlay_lock_item);
    let _ = menu.append(&recording_item);
    let _ = menu.append(&history_item);
    let _ = menu.append(&replay_item);
    let _ = menu.append(&gpu_menu.submenu);
    let _ = menu.append(&control_item);
    let _ = menu.append(&mic_item);
    let _ = menu.append(&notifications_item);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&settings_item);
    let _ = menu.append(&about_item);
    let _ = menu.append(&status_item);
    let _ = menu.append(&docs_item);
    let _ = menu.append(&updater_item);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit_item);

    let icon = if logging_enabled {
        let bytes = include_bytes!("../../assets/tray-recording.png");
        let img = image::load_from_memory(bytes)
            .expect("tray-recording.png")
            .to_rgba8();
        let (w, h) = img.dimensions();
        Icon::from_rgba(img.into_raw(), w, h).expect("tray recording icon rgba")
    } else {
        load_tray_icon()
    };
    // No native tooltip: hovering the icon shows the app's own card instead
    // (`app/tray_card.rs`, #290) — name, recording state and wireless
    // batteries in colour — which a plain-text tooltip would sit on top of.
    // The patched tray-icon registers in notify-icon version 4, where the tip
    // is never shown as a tooltip; it only names the icon for screen readers.
    // Without a tip Windows 11 draws an empty tooltip box over the card (#359).
    // Icons left by a copy that was ended without closing (a crash, Task
    // Manager) stay in the tray until the mouse passes over them.
    purge_dead_icons();
    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        // Left opens the app (see `app::background`), right the menu.
        .with_menu_on_left_click(false)
        .with_icon(icon)
        .with_tooltip("VANTA")
        .build()
        .expect("tray icon");

    Tray {
        icon: tray_icon,
        settings_id,
        about_id,
        status_id,
        updater_id,
        docs_id,
        history_id,
        control_id,
        quit_id,
        recording_id,
        replay_id,
        overlay_id,
        overlay_lock_id,
        mic_id,
        notifications_id,
        gpu_menu,
        recording_item,
        replay_item,
        replay: std::cell::Cell::new(Mark::Off),
        recording_dot: std::cell::Cell::new(logging_enabled),
        overlay_lock_item,
        mic_item,
        notifications_item,
    }
}

impl Tray {
    /// "Mute Microphone" (green) / "Unmute Microphone" (red, struck
    /// through) for `Some(muted)`; "No microphone", greyed out, for `None`
    /// (#425). The row always stays, so the state is visible at a glance.
    pub fn set_microphone(&mut self, state: Option<bool>) {
        self.mic_item.set_text(match state {
            Some(true) => crate::i18n::tr("Unmute Microphone"),
            Some(false) => crate::i18n::tr("Mute Microphone"),
            None => crate::i18n::tr("No microphone"),
        });
        self.mic_item.set_enabled(state.is_some());
        self.mic_item.set_icon(Some(menu_icons::microphone(state)));
    }

    /// The master switch's row: what a click does next, with a bell that is
    /// struck through while notifications are off.
    pub fn set_notifications(&self, on: bool) {
        self.notifications_item.set_text(notifications_label(on));
        self.notifications_item.set_icon(Some(menu_icons::bell(on)));
    }

    /// What the instant replay is doing: its row in the menu says it, and
    /// the icon carries a green mark for as long as the screen is being
    /// captured.
    pub fn set_replay(&self, mark: Mark) {
        if self.replay.replace(mark) == mark {
            return;
        }
        self.replay_item.set_text(replay_label(mark));
        self.replay_item.set_icon(Some(menu_icons::replay(mark)));
        self.set_icon_variant(self.recording_dot.get());
    }

    pub fn set_recording(&self, enabled: bool) {
        let label = if enabled {
            crate::i18n::tr("Stop Recording")
        } else {
            crate::i18n::tr("Start Recording")
        };
        self.recording_item.set_text(label);
        self.recording_item.set_icon(Some(if enabled {
            menu_icons::record_dot(255)
        } else {
            menu_icons::record_start()
        }));
        self.set_icon_variant(enabled);
    }

    /// Swaps both the tray icon glyph and the recording menu row's icon
    /// between bright/dim red — used to blink the recording indicator in
    /// sync while a session is active.
    pub fn set_recording_blink(&self, dot_visible: bool) {
        self.set_icon_variant(dot_visible);
        self.recording_item
            .set_icon(Some(menu_icons::record_dot(if dot_visible {
                255
            } else {
                90
            })));
    }

    /// Flips the "Lock/Unlock Overlay" row's label and padlock icon to match
    /// the current click-through state. Called from the tray toggle itself,
    /// the global hotkey, and the Settings dialog's Click-Through switch —
    /// whichever path changed `Settings.overlay_click_through`.
    pub fn set_overlay_lock(&self, locked: bool) {
        let label = if locked {
            crate::i18n::tr("Unlock Overlay")
        } else {
            crate::i18n::tr("Lock Overlay")
        };
        self.overlay_lock_item.set_text(label);
        self.overlay_lock_item
            .set_icon(Some(menu_icons::lock(locked)));
    }

    fn set_icon_variant(&self, dot: bool) {
        self.recording_dot.set(dot);
        let bytes: &[u8] = if dot {
            include_bytes!("../../assets/tray-recording.png")
        } else {
            include_bytes!("../../assets/tray.png")
        };
        if let Ok(img) = image::load_from_memory(bytes) {
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut rgba = rgba.into_raw();
            if self.replay.get() == Mark::Capturing {
                draw_capture_mark(&mut rgba, w, h);
            }
            if let Ok(icon) = Icon::from_rgba(rgba, w, h) {
                let _ = self.icon.set_icon(Some(icon));
            }
        }
    }
}

/// Clears tray icons whose program is gone: Windows only drops them when
/// the mouse moves over them, so a mouse move is sent across each part of
/// the notification area (shown and overflow). Nothing is clicked.
#[cfg(windows)]
#[allow(unsafe_code)]
fn purge_dead_icons() {
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, GetClientRect, SendMessageW, WM_MOUSEMOVE,
    };
    fn sweep(toolbar: HWND) {
        let mut r = RECT::default();
        // SAFETY: plain queries and a mouse-move message to a shell toolbar.
        unsafe {
            if toolbar.is_invalid() || GetClientRect(toolbar, &mut r).is_err() {
                return;
            }
            let mut y = 0;
            while y < r.bottom {
                let mut x = 0;
                while x < r.right {
                    let at = ((y as u32) << 16) | (x as u32 & 0xFFFF);
                    SendMessageW(
                        toolbar,
                        WM_MOUSEMOVE,
                        Some(WPARAM(0)),
                        Some(LPARAM(at as isize)),
                    );
                    x += 8;
                }
                y += 8;
            }
        }
    }
    // SAFETY: class names are NUL-terminated literals.
    unsafe {
        if let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), None) {
            if let Ok(notify) = FindWindowExW(Some(tray), None, w!("TrayNotifyWnd"), None) {
                if let Ok(pager) = FindWindowExW(Some(notify), None, w!("SysPager"), None) {
                    if let Ok(bar) = FindWindowExW(Some(pager), None, w!("ToolbarWindow32"), None) {
                        sweep(bar);
                    }
                }
            }
        }
        if let Ok(over) = FindWindowW(w!("NotifyIconOverflowWindow"), None) {
            if let Ok(bar) = FindWindowExW(Some(over), None, w!("ToolbarWindow32"), None) {
                sweep(bar);
            }
        }
    }
}

#[cfg(not(windows))]
fn purge_dead_icons() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn g14() -> Vec<String> {
        vec![
            "AMD Radeon(TM) 890M Graphics".to_string(),
            "NVIDIA GeForce RTX 5070 Ti Laptop GPU".to_string(),
        ]
    }

    #[test]
    fn the_capture_mark_sits_in_the_bottom_corner_only() {
        let (w, h) = (32u32, 32u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        draw_capture_mark(&mut px, w, h);
        let at = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // The dot's middle is the green of "capturing", fully opaque.
        assert_eq!(at(24, 24), [52, 199, 89, 255]);
        // The rest of the icon is untouched.
        assert_eq!(at(0, 0), [0, 0, 0, 0]);
        assert_eq!(at(8, 24), [0, 0, 0, 0]);
        assert_eq!(at(24, 8), [0, 0, 0, 0]);
    }

    #[test]
    fn gpu_menu_ids_round_trip() {
        assert_eq!(gpu_choice_from_menu_id(&gpu_menu_id(None)), Some(None));
        let name = "NVIDIA GeForce RTX 5070 Ti Laptop GPU";
        assert_eq!(
            gpu_choice_from_menu_id(&gpu_menu_id(Some(name))),
            Some(Some(name.to_string()))
        );
    }

    #[test]
    fn gpu_menu_id_rejects_other_menu_rows() {
        assert_eq!(gpu_choice_from_menu_id(&MenuId::new("42")), None);
        assert_eq!(gpu_choice_from_menu_id(&MenuId::new("gpu:")), None);
    }

    #[test]
    fn selected_gpu_index_none_preference_is_automatic() {
        assert_eq!(selected_gpu_index(&g14(), None), None);
    }

    #[test]
    fn selected_gpu_index_exact_name() {
        assert_eq!(
            selected_gpu_index(&g14(), Some("NVIDIA GeForce RTX 5070 Ti Laptop GPU")),
            Some(1)
        );
    }

    #[test]
    fn selected_gpu_index_tolerates_another_spelling() {
        // Saved from the GPU panel's click dots (a name without "(TM)").
        assert_eq!(
            selected_gpu_index(&g14(), Some("AMD Radeon 890M Graphics")),
            Some(0)
        );
    }

    #[test]
    fn selected_gpu_index_unknown_gpu_is_automatic() {
        assert_eq!(selected_gpu_index(&g14(), Some("GTX 1080")), None);
        assert_eq!(selected_gpu_index(&[], Some("GTX 1080")), None);
    }
}
