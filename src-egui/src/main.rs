#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;

use app::state::{DialogStates, FontAtlasRefresh, GpuRecovery, OverlayState, RecordingIndicator};
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tzt_core::control;
use tzt_core::{debug, hardware, logging, microphone, settings};
use tzt_rig::gpu_guard::{install_gpu_loss_guard, log_render_adapter};
use tzt_rig::hotkey;
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::poll::{poll_loop, PollMode, PollModeHandle};
use tzt_rig::problems;
use tzt_rig::runtime::Runtime;
use tzt_rig::tray::{build_tray, Tray, TrayCmd};
use tzt_rig::{alerts, theme, windows, PollStats};
#[cfg(windows)]
use tzt_rig::{win32_dark_mode, win_opacity};

fn app_data_dir() -> PathBuf {
    let appdata = std::env::var("APPDATA").unwrap_or_else(|_| ".".to_string());
    let dir = PathBuf::from(appdata).join("com.vanta.app");
    move_old_data(&dir);
    dir
}

/// The settings and files from before the app was called VANTA, moved over
/// once, so nothing set up is lost.
fn move_old_data(dir: &std::path::Path) {
    let Some(parent) = dir.parent() else {
        return;
    };
    let old = parent.join("com.3zt.rig");
    if dir.exists() || !old.is_dir() {
        return;
    }
    fn copy(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)?.flatten() {
            let name = entry
                .file_name()
                .to_string_lossy()
                .replace("3zt-rig", "vanta");
            let target = to.join(name);
            if entry.file_type()?.is_dir() {
                copy(&entry.path(), &target)?;
            } else {
                std::fs::copy(entry.path(), target)?;
            }
        }
        Ok(())
    }
    if copy(&old, dir).is_err() {
        // Half a copy would hide the old settings: start clean instead.
        let _ = std::fs::remove_dir_all(dir);
    }
}

// ── eframe application ────────────────────────────────────────────────────────

struct TztRigApp {
    runtime: Runtime,
    receiver: mpsc::Receiver<PollStats>,
    tray_rx: mpsc::Receiver<TrayCmd>,
    /// Fires on the global hotkeys (see `hotkey.rs`; chords from Settings →
    /// Shortcuts, #569 — Ctrl+Alt+… by default): O to show/hide the overlay
    /// (same as the tray's "Toggle Overlay Mode" row), P to cycle the Control
    /// Center profile, F1…F9 to switch straight to one (#456), M to mute or
    /// unmute the microphone (#425).
    hotkey_rx: mpsc::Receiver<hotkey::HotkeyEvent>,
    /// The microphone's mute as the last telemetry tick saw it (#425,
    /// `PollStats::microphone`), so the tray row and hover card follow a
    /// change made anywhere; `None` while Windows has no microphone.
    microphone: Option<bool>,
    /// Control Center (#187): events pushed by `control_task` (connect/
    /// disconnect, capabilities, profile changes, apply results), drained
    /// into `runtime.control` each frame — see `Runtime::drain_control`.
    control_rx: mpsc::Receiver<control::ControlEvent>,
    /// Commands to `control_task` (apply a profile, refresh, release to
    /// firmware) — sent from the tray, hotkey, and Control Center window.
    control_cmd_tx: tokio::sync::mpsc::Sender<control::ControlCmd>,
    tray: Tray,
    /// The dialog windows' open/focus flags and state.
    dialogs: DialogStates,
    /// `runtime.control.safety_trips` already notified about.
    seen_safety_trips: u32,
    /// `runtime.control.last_apply_result` already notified about (#373).
    seen_apply_result: Option<control::ApplyResult>,
    // Shared settings (updated on save, applied each frame)
    current_settings: Arc<Mutex<settings::Settings>>,
    settings_reload: Arc<AtomicBool>,
    preferred_gpu: Arc<Mutex<Option<String>>>,
    /// Mirrors `runtime.control.active_profile` for `poll_loop`'s session-
    /// recording CSV column — `poll_loop` runs on its own tokio task with no
    /// access to `runtime`, so this is the cross-task handoff (see the
    /// `drain_control` call site in `update()`).
    active_profile_shared: Arc<Mutex<Option<String>>>,
    /// App rules (#307): the watcher thread's shared state — profile ids in,
    /// status and running programs out.
    /// The active profile's desktop background (#306).
    desktop_background: app::desktop_background::DesktopBackgroundSync,
    dir: Arc<PathBuf>,
    /// The hidden host window's handle, to wake it (`force_repaint`); found
    /// on the first frame, 0 until then.
    hwnd: isize,
    /// True when a DX12 adapter was found at startup: the overlay gets a
    /// DComp-backed transparent swap chain (see `main()`).
    dcomp_available: bool,
    /// Colour palette for dialog windows — switches between dark/light based on OS theme.
    dialog_colors: theme::DialogColors,
    /// Cached OS dark-mode flag; checked each frame to detect live theme switches.
    os_dark_mode: bool,
    /// The game overlay's window state (#183).
    overlay: OverlayState,
    /// The tray's recording indicator.
    recording: RecordingIndicator,
    /// The tray icon's hover card (#290).
    tray_card: app::tray_card::TrayCard,
    /// The capture panel (Alt+X).
    capture_panel: app::capture_panel::CapturePanel,
    /// The on-screen notice.
    toast: app::toast::Toast,
    /// The picture background's darkening and framing (see `PictureDim`).
    picture_dim: PictureDim,
    /// The island (the notch that opens), once the overlay first shows it.
    island: Option<tzt_rig::island::Island>,
    /// Font-atlas rebuilds after a minimize.
    font_atlas: FontAtlasRefresh,
    /// Shared with `SettingsWindow`; set by a startup background thread.
    battery_present: Arc<AtomicBool>,
    /// Relaunch after a lost GPU device.
    gpu_recovery: GpuRecovery,
    // ── Threshold alerts ─────────────────────────────────────────────────────
    /// Last time a notification fired for a given `"<component>_<level>"` key,
    /// e.g. `"cpu_warn"` — enforces `Settings.alert_cooldown_secs` per alert.
    alert_cooldowns: HashMap<String, Instant>,
}

/// What the picture background should look like: the profile's pictures
/// (without their framing), how dark, and the custom framing.
#[derive(Clone, PartialEq)]
pub(crate) struct PictureWant {
    background: Option<tzt_core::desktop_background::DesktopBackground>,
    dim: f32,
    framing: Option<tzt_rig::picture_dim::Framing>,
}

/// The picture background's darkening and framing: what is shown, what
/// is wanted (and since when), and whether a picture or a preview is being
/// made.
#[derive(Default)]
pub(crate) struct PictureDim {
    shown: Option<PictureWant>,
    wanted: Option<(PictureWant, std::time::Instant)>,
    busy: std::sync::Arc<std::sync::atomic::AtomicBool>,
    previewing: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Bumped on every change: a finished picture only takes the preview
    /// away when nothing moved since.
    generation: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl TztRigApp {
    /// Keeps the picture background darkened and framed as set. While the
    /// setting moves, a live preview behind the icons follows it at once
    /// (`wallpaper_preview`); once it rests, the finished picture goes to
    /// Windows — one change, so the desktop fades once — and the preview
    /// steps aside when Windows shows it.
    fn update_picture_dim(&mut self, want: PictureWant) {
        use std::sync::atomic::Ordering;
        use std::time::{Duration, Instant};
        let pd = &mut self.picture_dim;
        let Some(shown) = &pd.shown else {
            pd.shown = Some(want);
            return;
        };
        if *shown == want {
            pd.wanted = None;
            return;
        }
        let changed_at = match &pd.wanted {
            Some((w, at)) if *w == want => *at,
            _ => {
                pd.wanted = Some((want.clone(), Instant::now()));
                pd.generation.fetch_add(1, Ordering::Relaxed);
                // The preview follows every move, one at a time.
                if !pd.previewing.swap(true, Ordering::Relaxed) {
                    let dir = self.dir.clone();
                    let flag = std::sync::Arc::clone(&pd.previewing);
                    let w = want.clone();
                    std::thread::spawn(move || {
                        let frames = tzt_rig::picture_dim::preview_frames(
                            &dir,
                            w.background.as_ref(),
                            w.dim,
                            w.framing.as_ref(),
                        );
                        if !frames.is_empty() {
                            tzt_rig::wallpaper_preview::show(frames);
                        }
                        flag.store(false, Ordering::Relaxed);
                    });
                } else {
                    // Picked up on a later frame.
                    pd.wanted = None;
                }
                Instant::now()
            }
        };
        if changed_at.elapsed() < Duration::from_millis(300) || pd.busy.load(Ordering::Relaxed) {
            return;
        }
        pd.shown = Some(want.clone());
        pd.wanted = None;
        let dir = self.dir.clone();
        let busy = std::sync::Arc::clone(&pd.busy);
        let generation = std::sync::Arc::clone(&pd.generation);
        let this = generation.load(Ordering::Relaxed);
        busy.store(true, Ordering::Relaxed);
        std::thread::spawn(move || {
            if let Err(e) = tzt_rig::picture_dim::apply(
                &dir,
                want.background.as_ref(),
                want.dim,
                want.framing.as_ref(),
                false,
            ) {
                tzt_core::debug::log_warn(&dir, &format!("picture dim: {e}"));
            }
            busy.store(false, Ordering::Relaxed);
            // Windows fades the new picture in; the preview leaves after.
            std::thread::sleep(Duration::from_millis(900));
            if generation.load(Ordering::Relaxed) == this {
                tzt_rig::wallpaper_preview::hide();
            }
        });
    }

    // 23: everything main() sets up before the window exists, handed over once.
    // An `AppInit` struct would only rename the list (#680, left as is).
    #[allow(clippy::too_many_arguments)]
    fn new(
        runtime: Runtime,
        receiver: mpsc::Receiver<PollStats>,
        tray_rx: mpsc::Receiver<TrayCmd>,
        hotkey_rx: mpsc::Receiver<hotkey::HotkeyEvent>,
        control_rx: mpsc::Receiver<control::ControlEvent>,
        control_cmd_tx: tokio::sync::mpsc::Sender<control::ControlCmd>,
        dcomp_available: bool,
        tray: Tray,
        current_settings: Arc<Mutex<settings::Settings>>,
        settings_reload: Arc<AtomicBool>,
        dir: Arc<PathBuf>,
        preferred_gpu: Arc<Mutex<Option<String>>>,
        active_profile_shared: Arc<Mutex<Option<String>>>,
        updater_win: Arc<Mutex<windows::updater::UpdaterState>>,
        updater_open: Arc<AtomicBool>,
        updater_focus: Arc<AtomicBool>,
        gpu_lost: Arc<AtomicBool>,
        gpu_started_at: Instant,
        gpu_retry_count: u32,
        recording_active_shared: Arc<AtomicBool>,
        tray_card: app::tray_card::TrayCard,
    ) -> Self {
        let init_settings = current_settings.lock_safe().clone();
        let gpu_names = tray.gpu_menu.names();
        // Battery presence for Settings (Battery panel / overlay metric).
        // Detected once in the background — it's a WMI query and used to run
        // (as PowerShell, ~1 s) on the UI thread every time Settings opened.
        // Starts `true` (option enabled) until the answer arrives.
        let battery_present = Arc::new(AtomicBool::new(true));
        {
            let flag = battery_present.clone();
            let dir = dir.clone();
            std::thread::spawn(move || {
                let present = hardware::detect_battery_present();
                debug::log_debug(&dir, &format!("hardware: battery_present={present}"));
                flag.store(present, Ordering::Relaxed);
            });
        }
        Self {
            runtime,
            receiver,
            tray_rx,
            hotkey_rx,
            control_rx,
            control_cmd_tx,
            tray,
            dialogs: DialogStates::new(
                windows::settings::SettingsWindow::from_settings(&init_settings, gpu_names),
                updater_win,
                updater_open,
                updater_focus,
            ),
            seen_safety_trips: 0,
            seen_apply_result: None,
            microphone: None,
            current_settings,
            settings_reload,
            preferred_gpu,
            active_profile_shared,
            desktop_background: app::desktop_background::DesktopBackgroundSync::new(
                dir.as_ref().clone(),
            ),
            dir,
            hwnd: 0,
            dcomp_available,
            os_dark_mode: {
                #[cfg(windows)]
                {
                    win32_dark_mode::is_system_dark_mode()
                }
                #[cfg(not(windows))]
                {
                    true
                }
            },
            dialog_colors: {
                #[cfg(windows)]
                {
                    if win32_dark_mode::is_system_dark_mode() {
                        theme::DialogColors::dark()
                    } else {
                        theme::DialogColors::light()
                    }
                }
                #[cfg(not(windows))]
                {
                    theme::DialogColors::dark()
                }
            },
            overlay: OverlayState::new(&init_settings),
            recording: RecordingIndicator {
                active: false,
                active_shared: recording_active_shared,
                blink_on: true,
                blink_at: Instant::now(),
            },
            tray_card,
            capture_panel: Default::default(),
            toast: Default::default(),
            picture_dim: PictureDim::default(),
            island: None,
            font_atlas: FontAtlasRefresh {
                stale: false,
                rebuilt_at: Instant::now(),
                toggle: false,
            },
            battery_present,
            gpu_recovery: GpuRecovery {
                lost: gpu_lost,
                relaunch_triggered: false,
                started_at: gpu_started_at,
                retry_count: gpu_retry_count,
            },
            alert_cooldowns: HashMap::new(),
        }
    }

    /// Fired once, from `ui()`, when `gpu_guard`'s device-error callbacks
    /// have flagged a fatal wgpu error (most commonly a hybrid iGPU/dGPU
    /// switch invalidating the D3D12 device mid-session). Spawns a fresh
    /// instance of the app — unless a persistent-failure budget is
    /// exhausted — and closes this one gracefully via
    /// `ViewportCommand::Close`. Deliberately never `process::exit`: an
    /// abrupt exit skips wgpu's teardown and can leak GPU/desktop-heap
    /// resources across the spawn, the same failure mode already worked
    /// around for the wallpaper host (see its `refresh_settings` doc comment).
    fn trigger_gpu_relaunch(&self, ctx: &egui::Context) {
        const MAX_RETRIES: u32 = 3;
        // Only count against the retry budget if THIS process itself died
        // within seconds of starting — a GPU error after a long healthy run
        // (the common case: hybrid-GPU switches happen at most a few times a
        // day) always gets a full, unthrottled retry.
        let fast_fail = self.gpu_recovery.started_at.elapsed() < Duration::from_secs(10);
        let attempt = if fast_fail {
            self.gpu_recovery.retry_count + 1
        } else {
            1
        };
        if attempt > MAX_RETRIES {
            debug::log_error(
                &self.dir,
                "gpu: device error repeated too quickly — giving up on relaunch \
                 (reopen VANTA manually once the GPU state has settled)",
            );
        } else {
            match std::env::current_exe().and_then(|exe| {
                std::process::Command::new(exe)
                    .env("TZT_RIG_GPU_RETRY_COUNT", attempt.to_string())
                    .spawn()
            }) {
                Ok(_) => debug::log_warn(
                    &self.dir,
                    &format!("gpu: device error — relaunching (attempt {attempt}/{MAX_RETRIES})"),
                ),
                Err(e) => {
                    debug::log_error(&self.dir, &format!("gpu: relaunch failed — {e}"));
                }
            }
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    #[cfg(windows)]
    /// Checks the just-arrived `self.runtime.latest` sample against
    /// `Settings.thresholds` and fires a Windows balloon-tip notification for
    /// any newly-breached, not-yet-cooled-down component. Pure comparison
    /// logic lives in `alerts::pending_alerts`; this just applies the
    /// notify-on-warn/crit gates and the per-alert cooldown, and sends.
    fn check_alerts(&mut self) {
        let (notify_warn, notify_crit, cooldown_secs, settings) = {
            let s = self.current_settings.lock_safe();
            (
                s.notify_on_warn,
                s.notify_on_crit,
                s.alert_cooldown_secs,
                s.clone(),
            )
        };
        if !notify_warn && !notify_crit {
            return;
        }
        for alert in alerts::pending_alerts(&self.runtime.latest, &settings) {
            let gated = match alert.level {
                alerts::AlertLevel::Warn => !notify_warn,
                alerts::AlertLevel::Crit => !notify_crit,
            };
            if gated {
                continue;
            }
            let level_key = match alert.level {
                alerts::AlertLevel::Warn => "warn",
                alerts::AlertLevel::Crit => "crit",
            };
            let key = format!("{}_{level_key}", alert.component);
            let due = self
                .alert_cooldowns
                .get(&key)
                .is_none_or(|last| last.elapsed().as_secs() >= cooldown_secs);
            if !due {
                continue;
            }
            self.alert_cooldowns.insert(key, Instant::now());

            let title = match alert.level {
                alerts::AlertLevel::Warn => "Warning",
                alerts::AlertLevel::Crit => "Critical",
            };
            let message = format!("{}: {:.0}", alert.label, alert.value);
            // Off the UI thread — the first toast loads the notification
            // platform.
            std::thread::spawn(move || {
                let _ = tzt_rig::notify::send(title, &message);
            });
        }
    }

    /// Sends `ControlCmd::ApplyProfile` to `control_task` — shared by the
    /// tray's profile submenu and `cycle_profile`. Fire-and-forget: the
    /// result comes back later as a `ControlEvent::ApplyResult`/
    /// `ActiveProfile`, folded into `runtime.control` by `drain_control`.
    fn apply_profile(&mut self, id: String) {
        let _ = self
            .control_cmd_tx
            .try_send(control::ControlCmd::ApplyProfile(id));
    }

    /// The next-profile shortcut (Ctrl+Alt+P by default): advances to the next profile in `runtime.control.profiles`
    /// (wrapping), applies it, and fires a toast — same notification
    /// mechanism as temperature alerts (`check_alerts`) — so the switch is
    /// visible even when the dashboard itself isn't (floating/overlay/
    /// wallpaper modes).
    fn cycle_profile(&mut self) {
        let profiles = &self.runtime.control.profiles;
        if profiles.is_empty() {
            return;
        }
        let current_idx = self
            .runtime
            .control
            .active_profile
            .as_deref()
            .and_then(|active| profiles.iter().position(|p| p.id == active));
        let next = &profiles[current_idx.map_or(0, |i| (i + 1) % profiles.len())];
        let (id, name) = (next.id.clone(), next.name.clone());
        self.apply_profile(id);
        self.notify_profile_switched(name);
    }

    /// The profile shortcuts (Ctrl+Alt+F1…F9 by default): the profile at that position in the profile bar
    /// (#456), with the same toast as cycling; nothing when there is no such
    /// profile or it is already active.
    fn switch_to_profile(&mut self, index: usize) {
        let control = &self.runtime.control;
        let Some(profile) = control.profiles.get(index) else {
            return;
        };
        if control.active_profile.as_deref() == Some(profile.id.as_str()) {
            return;
        }
        let (id, name) = (profile.id.clone(), profile.name.clone());
        self.apply_profile(id);
        self.notify_profile_switched(name);
    }

    /// The profile's name after a shortcut switched to it, unless turned off
    /// in Settings → Notifications (#601).
    fn notify_profile_switched(&self, name: String) {
        if !self.current_settings.lock_safe().profile_notify {
            return;
        }
        std::thread::spawn(move || {
            let _ = tzt_rig::notify::send("Profile", &name);
        });
    }

    /// Re-reads the microphone's mute from Windows (#425) and moves the tray
    /// row along — a change made in Windows, in a call app or with the
    /// headset's own button (where Windows sees it) shows within a tick.
    fn refresh_microphone(&mut self) {
        let now = self.runtime.latest.microphone;
        if now != self.microphone {
            self.tray.set_microphone(now);
            self.microphone = now;
        }
    }

    /// The microphone shortcut (Ctrl+Alt+M by default) and the tray's "Mute/Unmute Microphone" row: flips the
    /// chosen microphone's mute in Windows (Settings → General; by default
    /// the one Windows uses for calls) and — unless turned off under
    /// Notifications — says which way it went in a toast, since a hotkey
    /// gives no other feedback (#425).
    fn toggle_microphone(&mut self) {
        let (device, notify) = {
            let s = self.current_settings.lock_safe();
            (s.microphone_device.clone(), s.microphone_notify)
        };
        match microphone::toggle(device.as_deref()) {
            Ok(mic) => {
                let body = format!("{} {}", mic.name, if mic.muted { "muted" } else { "on" });
                debug::log_debug(&self.dir, &format!("microphone: {body}"));
                self.tray.set_microphone(Some(mic.muted));
                self.microphone = Some(mic.muted);
                // The header's glyph draws from the last telemetry tick;
                // show the new state now rather than up to a second later.
                self.runtime.latest.microphone = Some(mic.muted);
                if notify {
                    std::thread::spawn(move || {
                        let _ = tzt_rig::notify::send("Microphone", &body);
                    });
                }
            }
            Err(e) => debug::log_warn(&self.dir, &format!("microphone: toggle failed: {e}")),
        }
    }

    /// One warning toast per critical-temperature fan override (#188), in the
    /// same notification style as temperature alerts. The service sends
    /// `safety_tripped` only on entering the critical state, so each counted
    /// event is a new trip.
    fn notify_fan_safety_trip(&mut self) {
        let control = &self.runtime.control;
        if control.safety_trips <= self.seen_safety_trips {
            return;
        }
        self.seen_safety_trips = control.safety_trips;
        let reason = control
            .safety_tripped
            .clone()
            .unwrap_or_else(|| "Critical temperature".to_owned());
        std::thread::spawn(move || {
            let _ = tzt_rig::notify::send(
                "Fan safety",
                &format!("{reason}. All controlled fans set to 100 %."),
            );
        });
    }

    /// A profile switch that failed or only partly applied while the Control
    /// Center is closed — from the hotkey, an app rule or the tray — raises one
    /// toast in the same words as the Control Center (#373).
    fn notify_profile_result(&mut self) {
        let current = self.runtime.control.last_apply_result.clone();
        let control_open = self.dialogs.control_open.load(Ordering::Relaxed);
        let notification = problems::apply_notification(
            self.seen_apply_result.as_ref(),
            current.as_ref(),
            control_open,
        );
        self.seen_apply_result = current;
        let Some(problem) = notification else {
            return;
        };
        // Off in Settings → Notifications (#601): Status → Problems still
        // lists it.
        if !self.current_settings.lock_safe().profile_problem_notify {
            return;
        }
        let body = problem.detail.unwrap_or(problem.message);
        std::thread::spawn(move || {
            let _ = tzt_rig::notify::send(&problem.title, &body);
        });
    }

    /// Works around lost font-atlas uploads, seen on a hybrid-GPU laptop at
    /// 175 % scaling after Win+D / minimize: random characters in the overlay
    /// rendered as blank gaps — a digit, `.`, `%` or `°` missing in one place
    /// but fine in another (egui caches glyphs per sub-pixel offset, so the
    /// same character at another x position is a separate atlas entry).
    ///
    /// egui keeps one font atlas shared by every viewport and uploads new
    /// glyphs as part of whichever viewport's pass ends next; a glyph whose
    /// upload is lost stays marked as cached but never reaches the GPU.
    /// egui-wgpu 0.34 drops the upload on a surface-less early return (and
    /// eframe skips it for a non-visible root) — fixed upstream in egui 0.35
    /// (emilk/egui#8250). This forces a full, fresh atlas upload after any
    /// observed minimize and periodically as a self-heal. Remove after the
    /// egui upgrade (#199).
    fn refresh_font_atlas_after_minimize(&mut self, ctx: &egui::Context) {
        let any_minimized =
            ctx.input(|i| i.raw.viewports.values().any(|v| v.minimized == Some(true)));
        if any_minimized {
            self.font_atlas.stale = true;
            return;
        }
        // Also rebuild periodically: a Win+D minimizes the root window too,
        // and a minimized root runs no frames at all, so the flag above never
        // gets a chance to see it — and uploads can also be lost with nothing
        // minimized (any surface-less viewport pass, e.g. the overlay while
        // it's hidden for its reveal burst). Cheap: re-rasterizes the ~100
        // glyphs in use.
        const PERIODIC: Duration = Duration::from_secs(30);
        if std::mem::take(&mut self.font_atlas.stale)
            || self.font_atlas.rebuilt_at.elapsed() >= PERIODIC
        {
            self.font_atlas.rebuilt_at = Instant::now();
            // The app's fonts (`fonts::app_font_definitions`; text sizes
            // are set via the style in `theme::apply_dashboard_fonts`) — but
            // `set_fonts` only schedules a rebuild if the passed-in
            // `FontDefinitions` differs from what's currently active (see
            // `Context::set_fonts`), so passing them unchanged every
            // time is a silent no-op forever. Alternate a sub-pixel,
            // invisible nudge so it always compares unequal.
            self.font_atlas.toggle = !self.font_atlas.toggle;
            ctx.set_fonts(Self::font_definitions_for_rebuild(self.font_atlas.toggle));
        }
    }

    /// `FontDefinitions::default()` with an imperceptible nudge to the
    /// primary font's tweak, alternated by `toggle` — see the call site in
    /// `refresh_font_atlas_after_minimize` for why this is needed instead of
    /// just passing `default()` directly.
    fn font_definitions_for_rebuild(toggle: bool) -> egui::FontDefinitions {
        let mut defs = tzt_rig::fonts::app_font_definitions();
        if let Some(hack) = defs.font_data.get_mut("Hack") {
            let mut data = (**hack).clone();
            data.tweak.scale = if toggle { 1.0 + f32::EPSILON } else { 1.0 };
            *hack = std::sync::Arc::new(data);
        }
        defs
    }

    /// Sets and persists the displayed GPU (`None` = automatic, highest VRAM).
    /// Set from the tray's "GPU" submenu.
    fn select_gpu(&mut self, pref: Option<String>) {
        let mut s = self.current_settings.lock_safe();
        s.preferred_gpu = pref;
        self.persist_settings_logged(&s);
        let pref = s.preferred_gpu.clone();
        drop(s);
        self.apply_preferred_gpu(pref);
        // Keep an open Settings dialog's draft in sync, otherwise its next
        // live-preview push (or Cancel) would revert this change.
        let mut win = self.dialogs.settings_win.lock_safe();
        win.draft.preferred_gpu = self.preferred_gpu.lock_safe().clone();
        win.original.preferred_gpu = win.draft.preferred_gpu.clone();
    }

    /// Hands `pref` to the poll loop and ticks the matching tray row.
    fn apply_preferred_gpu(&self, pref: Option<String>) {
        self.tray.gpu_menu.set_selected(pref.as_deref());
        *self.preferred_gpu.lock_safe() = pref;
    }
}

impl eframe::App for TztRigApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // The host window draws nothing (and sits off-screen).
        [0.0, 0.0, 0.0, 0.0]
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // A fatal wgpu device error (see `gpu_guard`) was flagged from off the
        // UI thread. Don't touch the (likely dead) device any further this
        // frame — kick off the relaunch-and-close sequence once and bail.
        if self.gpu_recovery.lost.load(Ordering::Relaxed) {
            if !self.gpu_recovery.relaunch_triggered {
                self.gpu_recovery.relaunch_triggered = true;
                self.trigger_gpu_relaunch(ui.ctx());
            }
            return;
        }

        // On the first frame: find the host window, to wake it from other
        // threads and windows.
        #[cfg(windows)]
        if self.hwnd == 0 {
            self.hwnd = win_opacity::find_hwnd(tzt_rig::HOST_TITLE);
        }

        self.refresh_font_atlas_after_minimize(ui.ctx());

        // Development: open the capture panel at start, to look at it.
        #[cfg(debug_assertions)]
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            if std::env::var_os("TZT_RIG_OPEN_PANEL").is_some() {
                ONCE.call_once(|| {
                    self.toggle_capture_panel();
                    if std::env::var("TZT_RIG_OPEN_PANEL").is_ok_and(|v| v == "filters") {
                        self.capture_panel.page = app::capture_panel::Page::Filters;
                    }
                });
            }
        }

        // Global hotkeys — drained here, before `render_overlay_viewport`
        // below, so a keypress takes effect the same frame it's noticed
        // instead of one frame late.
        let (wheel, alt_drag, wheel_opacity, taskbar, hide_start, picture) = {
            let s = self.current_settings.lock_safe();
            (
                s.tweak_volume_wheel,
                s.tweak_alt_drag,
                s.tweak_wheel_opacity,
                s.taskbar_style.clone(),
                s.tweak_hide_start,
                PictureWant {
                    background: s.desktop_background.clone().map(|mut b| {
                        b.view = None;
                        b.views.clear();
                        b
                    }),
                    // Rounded to the step a hand can see.
                    dim: (s.picture_dim as f32 * 100.0).round() / 100.0,
                    framing: s.desktop_background.as_ref().and_then(|b| {
                        (b.fit == tzt_core::desktop_background::Fit::Custom)
                            .then(|| (b.view.unwrap_or_default(), b.views.clone()))
                    }),
                },
            )
        };
        tzt_rig::tweaks::set_mouse(wheel, alt_drag, wheel_opacity);
        tzt_rig::tweaks::set_taskbar(&taskbar);
        {
            let s = self.current_settings.lock_safe();
            let video = s.video_wallpaper_enabled
                || s.desktop_background.as_ref().is_some_and(|b| {
                    let p = b.path.to_ascii_lowercase();
                    [".mp4", ".mkv", ".webm", ".mov", ".avi", ".wmv"]
                        .iter()
                        .any(|e| p.ends_with(e))
                });
            tzt_rig::conflicts::refresh(tzt_rig::conflicts::Using {
                taskbar_look: taskbar != "normal" && !taskbar.is_empty(),
                video_background: video,
                picture_background: s.desktop_background.is_some(),
                ..Default::default()
            });
        }
        tzt_rig::tweaks::set_hide_start(hide_start && !tzt_rig::tweaks::is_windows_11());
        self.update_picture_dim(picture);
        let capture = |r| {
            if let Some(link) = tzt_rig::capture_link::get() {
                link.request(r);
            }
        };
        while let Ok(event) = self.hotkey_rx.try_recv() {
            match event {
                // Same action as the tray's "Toggle Overlay Mode" row:
                // show/hide the overlay itself, the conventional in-game-
                // overlay hotkey behavior (the click-through lock has its own
                // shortcut, off by default, #594).
                hotkey::HotkeyEvent::ToggleOverlay => self.toggle_overlay_mode(),
                hotkey::HotkeyEvent::CycleProfile => self.cycle_profile(),
                hotkey::HotkeyEvent::ToggleMicMute => self.toggle_microphone(),
                hotkey::HotkeyEvent::SwitchProfile(index) => self.switch_to_profile(index),
                hotkey::HotkeyEvent::CapturePanel => self.toggle_capture_panel(),
                hotkey::HotkeyEvent::SaveReplay => {
                    capture(tzt_rig::capture_link::Request::SaveReplay)
                }
                hotkey::HotkeyEvent::RecordVideo => capture(tzt_rig::capture_link::Request::Record),
                hotkey::HotkeyEvent::Screenshot => {
                    capture(tzt_rig::capture_link::Request::Screenshot)
                }
                hotkey::HotkeyEvent::PinOnTop => {
                    #[cfg(windows)]
                    if let Some(on) = tzt_rig::tweaks::toggle_on_top() {
                        tzt_rig::capture_link::show_notice(
                            tzt_rig::i18n::tr(if on {
                                "Kept on top"
                            } else {
                                "No longer on top"
                            }),
                            "",
                            tzt_rig::capture_link::Notice::Done,
                        );
                    }
                }
                // The tray menu's actions (#594): exactly what its row does.
                other => {
                    if let Some(cmd) = other.tray_cmd() {
                        self.run_tray_cmd(ui.ctx(), cmd);
                    }
                }
            }
        }
        // The overlay and the tray's hover card: windows of their own.
        self.render_overlay_viewport(ui.ctx());
        self.render_capture_panel(ui.ctx());
        self.render_toast(ui.ctx());
        // The screen's colour filter, as set (only a change reaches Windows).
        let (filter, [sharpen, details, vignette, grain]) = {
            let s = self.current_settings.lock_safe();
            (s.screen_filter.matrix(), s.screen_filter.effects())
        };
        tzt_rig::screen_color::apply(filter);
        tzt_rig::screen_fx::apply(tzt_rig::screen_fx::Fx {
            sharpen,
            details,
            vignette,
            grain,
        });
        self.render_tray_card(ui.ctx());

        // Detect OS dark/light mode changes and refresh dialog colours accordingly.
        #[cfg(windows)]
        {
            let dark = win32_dark_mode::is_system_dark_mode();
            if dark != self.os_dark_mode {
                self.os_dark_mode = dark;
                self.dialog_colors = if dark {
                    theme::DialogColors::dark()
                } else {
                    theme::DialogColors::light()
                };
            }
        }

        // Pull latest stats from poll thread; push to sparklines only on new data.
        let new_stats = self.runtime.drain(&self.receiver);
        if new_stats {
            self.check_alerts();
            self.refresh_microphone();
        }

        // Control Center (#187): fold any control-pipe events (connect/
        // disconnect, capabilities, profile list/active changes, apply
        // results) into `runtime.control`. Same drain shape as telemetry,
        // on its own channel/cadence — never blocks on the pipe.
        if self.runtime.drain_control(&self.control_rx) {
            self.tray.profile_menu.sync(
                &self.runtime.control.profiles,
                self.runtime.control.active_profile.as_deref(),
            );
            self.tray
                .set_lamp_available(self.runtime.control.has_lamp());
            // Hand off to poll_loop for the session-recording CSV column —
            // poll_loop runs on its own tokio task with no access to `runtime`.
            *self.active_profile_shared.lock_safe() = self.runtime.control.active_profile.clone();
            self.follow_profile_look();
            self.notify_fan_safety_trip();
            self.notify_profile_result();
        }

        // Apply settings saved from the settings window.
        self.apply_reloaded_settings(ui.ctx());
        self.sync_desktop_background();

        // Fill the tray "GPU" submenu and Settings' GPU list in once the
        // background adapter detection reports back.
        let pref = self.preferred_gpu.lock_safe().clone();
        if let Some(names) = self.tray.gpu_menu.poll(pref.as_deref()) {
            self.dialogs.settings_win.lock_safe().set_gpu_names(names);
        }

        self.handle_tray_commands(ui.ctx());

        self.render_dialogs(ui);

        // The host window stays off-screen; it only keeps the app ticking.
        self.keep_host_hidden(ui.ctx());

        // While recording, blink the tray dot on/off so an active session reads
        // as an ongoing event rather than a static indicator.
        if self.recording.active {
            const BLINK_PERIOD: Duration = Duration::from_millis(600);
            if self.recording.blink_at.elapsed() >= BLINK_PERIOD {
                self.recording.blink_on = !self.recording.blink_on;
                self.recording.blink_at = Instant::now();
                self.tray.set_recording_blink(self.recording.blink_on);
            }
            ui.ctx().request_repaint_after(BLINK_PERIOD);
        } else {
            // Idle repaint rate: 1 fps regardless of whether a dialog is open.
            // Interaction responsiveness (hover, click, drag) is driven by OS input
            // events which wake eframe immediately — request_repaint_after only
            // matters when idle. All dialogs call main_ctx.request_repaint_of(ROOT)
            // on close, so the show_viewport_immediate cleanup on the next frame is
            // already fast.
            ui.ctx().request_repaint_after(Duration::from_secs(1));
        }
    }
}

impl TztRigApp {
    /// Keeps the host window off-screen: Windows can move it back (a
    /// resolution change, a screen unplugged), and it should never be seen.
    fn keep_host_hidden(&mut self, ctx: &egui::Context) {
        let on_screen = ctx
            .input(|i| i.viewport().outer_rect)
            .is_some_and(|r| r.left() > -10_000.0);
        if on_screen {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::Pos2::new(
                -32000.0, -32000.0,
            )));
        }
    }

    /// Follows the active Control Center profile with the app's look
    /// (#305): on a switch the current look is stored in the outgoing
    /// profile and the incoming one's is loaded; looks of deleted profiles
    /// are forgotten. The wallpaper host follows through its own reload of
    /// the settings file.
    fn follow_profile_look(&mut self) {
        let control = &self.runtime.control;
        let Some(id) = control.active_profile.clone() else {
            return;
        };
        let ids: Vec<&str> = control.profiles.iter().map(|p| p.id.as_str()).collect();
        let settings = self.current_settings.clone();
        let mut s = settings.lock_safe();
        let switched = settings::switch_profile_look(&mut s, &id);
        let pruned = !ids.is_empty() && settings::prune_profile_looks(&mut s, &ids);
        if switched.is_some() || pruned {
            self.persist_settings_logged(&s);
        }
        if switched == Some(true) {
            self.settings_reload.store(true, Ordering::Relaxed);
        }
    }

    /// Persist settings to disk, logging any failure — a failed write means
    /// a change is lost, which should never pass unnoticed.
    fn persist_settings_logged(&self, s: &settings::Settings) {
        if let Err(e) = settings::persist_settings(&self.dir, s) {
            debug::log_error(&self.dir, &format!("settings: persist failed — {e}"));
        }
    }
}

// ── Entry point ───────────────────────────────────────────────────────────────

fn main() {
    // The elevated helper for tweaks and the Game Optimizer: does the one
    // job in the request file and exits, before anything else starts.
    let args: Vec<String> = std::env::args().collect();
    if let Some(i) = args.iter().position(|a| a == "--tweaks") {
        let dir = app_data_dir();
        #[cfg(windows)]
        tzt_rig::tweaks_runner::lower_priority();
        let code = args.get(i + 1).map_or(2, |f| {
            tzt_core::tweaks::run_request(&dir, std::path::Path::new(f))
        });
        std::process::exit(code);
    }
    // The Windows 11 taskbar look, set from the command line (`--taskbar-look
    // acrylic`, or normal): stored, laid by the engine in Explorer, and the
    // outcome written to `%TEMP%\vanta-taskbar-look.txt`.
    #[cfg(windows)]
    if let Some(i) = args.iter().position(|a| a == "--taskbar-look") {
        let style = args.get(i + 1).map_or("normal", String::as_str);
        vanta_shell::host::set_style(style);
        let outcome = if style == "normal" && vanta_shell::host::refresh() {
            tzt_core::tweaks::restart_explorer();
            "normal (Explorer started over)".to_owned()
        } else if vanta_shell::host::refresh() {
            "refreshed".to_owned()
        } else if style == "normal" {
            "normal (engine not loaded)".to_owned()
        } else {
            let dll = std::env::current_exe()
                .ok()
                .and_then(|e| e.parent().map(|d| d.join("vanta_shell.dll")));
            match dll {
                Some(d) if d.exists() => match vanta_shell::host::inject(&d) {
                    Ok(pid) => format!("loaded into Explorer {pid}"),
                    Err(e) => e,
                },
                _ => "vanta_shell.dll is missing".to_owned(),
            }
        };
        let _ = std::fs::write(
            std::env::temp_dir().join("vanta-taskbar-look.txt"),
            format!("{style}: {outcome}"),
        );
        return;
    }
    // Administrator rights, asked for once (see `elevation`).
    if let tzt_rig::elevation::Start::Exit = tzt_rig::elevation::start(&app_data_dir(), args) {
        return;
    }
    // If another instance is already running, focus it and exit instead of
    // starting a second one.
    #[cfg(windows)]
    if tzt_rig::single_instance::ensure_single_instance() {
        return;
    }
    // Earlier versions hid shortcut arrows with an icon newer Windows 11
    // draws as a black square: swapped for VANTA's see-through one.
    std::thread::spawn(tzt_rig::aesthetics::fix_old_arrow);

    // Opt the process into dark mode for OS-drawn UI elements (tray context menu).
    #[cfg(windows)]
    win32_dark_mode::enable();

    let dir = app_data_dir();
    app::startup::init_logging(&dir);
    if let Err(e) = tzt_rig::notify::register(&dir) {
        debug::log_warn(&dir, &format!("notifications: app id not registered: {e}"));
    }
    tzt_rig::notify::watch_setting();

    let s = settings::load_settings(&dir);
    // The tray menu is built before the first frame, in this language.
    tzt_rig::i18n::set_language(&s.language);
    tzt_rig::fonts::set_preferred(&s.ui_font);
    debug::log_debug(&dir, &tzt_rig::fonts::describe());
    // Two workers: a 1 Hz poll loop and the control pipe, all async (blocking
    // work goes to spawn_blocking's own pool) — not one per core (#467).
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("tokio runtime");

    // Close any session left open by an unclean shutdown and best-effort import
    // legacy daily-rolling logs, before the poll loop (or the tray/UI) can see
    // the session index.
    logging::reconcile_sessions_on_startup(&dir);

    let preferred_gpu_arc: Arc<Mutex<Option<String>>> =
        Arc::new(Mutex::new(s.preferred_gpu.clone()));
    let current_settings_shared = Arc::new(Mutex::new(settings::load_settings(&dir)));
    let (tx, rx) = mpsc::sync_channel::<PollStats>(4);
    let dir_clone = dir.clone();
    let pref_poll = preferred_gpu_arc.clone();
    let settings_poll = current_settings_shared.clone();
    // The video background and the picture quality follow the live settings.
    tzt_rig::video_supervisor::start(current_settings_shared.clone(), dir.clone());
    let poll_mode = PollModeHandle::new(PollMode::Full);
    let poll_mode_loop = poll_mode.clone();
    // Control Center (#187) active profile id, for the session-recording CSV
    // column — updated by the UI thread whenever `ControlState.active_profile`
    // changes (see the `drain_control` call site below).
    let active_profile_arc: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let active_profile_poll = active_profile_arc.clone();
    // Restarted after a panic (#219) — the readings would freeze otherwise.
    runtime.spawn(debug::supervise(
        dir_clone.clone(),
        "Poll loop",
        move || {
            poll_loop(
                tx.clone(),
                dir_clone.clone(),
                pref_poll.clone(),
                settings_poll.clone(),
                poll_mode_loop.clone(),
                active_profile_poll.clone(),
            )
        },
    ));

    let dcomp_available = app::startup::probe_dcomp(&runtime);
    debug::log_debug(&dir, &format!("startup: dcomp_available={dcomp_available}"));

    let options = app::startup::native_options(dcomp_available);

    eframe::run_native(
        // eframe's app id, not a window title (those are "VANTA …"):
        // kept as it was.
        "TztRig",
        options,
        Box::new(|cc| {
            let mut visuals = egui::Visuals::dark();
            // Suppress egui's built-in panel backgrounds; clear_color provides the base fill.
            visuals.panel_fill = egui::Color32::TRANSPARENT;
            // Popups (ComboBox, tooltips) use window_fill — keep it solid so they're readable.
            visuals.window_fill = egui::Color32::from_gray(28);
            // Default body text colour: #b8cce8
            visuals.override_text_color = Some(theme::C_TEXT);
            cc.egui_ctx.set_visuals(visuals);

            // Larger font sizes for readability on a portrait monitor.
            theme::apply_dashboard_fonts(&cc.egui_ctx);

            // A fresh launch never has an active recording session — any session left
            // open by an unclean shutdown was already closed by reconcile_sessions_on_startup.
            let overlay_locked_init = current_settings_shared.lock_safe().overlay_click_through;
            let gpu_names_rx = app::background::spawn_gpu_name_detection(&dir, &cc.egui_ctx);
            let tray = build_tray(false, overlay_locked_init, gpu_names_rx);

            // Global hotkeys (Settings → Shortcuts, #569). The listener
            // thread outlives this closure (runs for the process lifetime),
            // so the JoinHandle is intentionally dropped rather than joined;
            // `apply_reloaded_settings` hands it changed chords.
            let (hotkey_tx, hotkey_rx) = mpsc::channel::<hotkey::HotkeyEvent>();
            #[cfg(windows)]
            let _ = tzt_rig::hotkey::spawn(
                dir.clone(),
                current_settings_shared.lock_safe().shortcuts.clone(),
                hotkey_tx,
                cc.egui_ctx.clone(),
            );

            // Instant replay, recording and screenshots (Alt+X, Alt+F10,
            // Alt+F9, Alt+F1): its own process, run while needed.
            {
                let ctx = cc.egui_ctx.clone();
                let notices = current_settings_shared.clone();
                tzt_rig::capture_link::start(
                    current_settings_shared.clone(),
                    dir.clone(),
                    move |e| {
                        // A problem always shows; the rest as set.
                        let show = matches!(e, tzt_capture::protocol::Event::Error(_))
                            || notices.lock_safe().capture_notices;
                        if show {
                            tzt_rig::capture_link::toast(e);
                        }
                        ctx.request_repaint();
                    },
                );
            }

            let (control_cmd_tx, control_rx) = app::background::spawn_control_task(&runtime, &dir);

            // Mirrors `TztRigApp.recording_active` for the tray thread (#177).
            let recording_active_shared = Arc::new(AtomicBool::new(false));
            let tray_card = app::tray_card::TrayCard::default();
            let tray_rx = app::background::spawn_tray_event_thread(
                &tray,
                &dir,
                &cc.egui_ctx,
                recording_active_shared.clone(),
                tray_card.anchor.clone(),
            );

            let current_settings = current_settings_shared;
            let settings_reload = Arc::new(AtomicBool::new(false));
            let dir_arc = Arc::new(dir.clone());
            let app_runtime = Runtime::new(&cc.egui_ctx, &s);

            // Survive a hybrid iGPU/dGPU switch: without this, a fatal wgpu
            // device error (e.g. the D3D12 adapter going away) falls through
            // to wgpu's default handler and panics the whole process — see
            // `gpu_guard`. `update()` checks this flag every frame.
            let gpu_lost = Arc::new(AtomicBool::new(false));
            if let Some(render_state) = cc.wgpu_render_state.as_ref() {
                log_render_adapter(render_state, &dir_arc);
                install_gpu_loss_guard(
                    render_state,
                    cc.egui_ctx.clone(),
                    dir_arc.clone(),
                    gpu_lost.clone(),
                );
            }
            let gpu_started_at = Instant::now();
            let gpu_retry_count: u32 = std::env::var("TZT_RIG_GPU_RETRY_COUNT")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);

            let (updater_win_bg, updater_open_bg, updater_focus_bg) =
                app::background::start_updater(
                    &runtime,
                    &dir,
                    &cc.egui_ctx,
                    current_settings.clone(),
                );

            let app = TztRigApp::new(
                app_runtime,
                rx,
                tray_rx,
                hotkey_rx,
                control_rx,
                control_cmd_tx,
                dcomp_available,
                tray,
                current_settings,
                settings_reload,
                dir_arc,
                preferred_gpu_arc,
                active_profile_arc,
                updater_win_bg,
                updater_open_bg,
                updater_focus_bg,
                gpu_lost,
                gpu_started_at,
                gpu_retry_count,
                recording_active_shared,
                tray_card,
            );
            // Started by hand (not with Windows, not after an update): open
            // the Control Center. Started again while running: the same.
            let requests = app.dialogs.open_requests.clone();
            let started_by_user = !tzt_rig::elevation::args()
                .iter()
                .any(|a| a == "--background" || a.starts_with("--just-updated="));
            if started_by_user {
                let mut r = requests.lock_safe();
                if r.is_none() {
                    *r = Some(tzt_rig::windows::OpenRequest::Control(
                        tzt_rig::windows::control::Page::Overview,
                    ));
                }
            }
            #[cfg(windows)]
            {
                let ctx = cc.egui_ctx.clone();
                tzt_rig::single_instance::listen_for_show(move || {
                    *requests.lock_safe() = Some(tzt_rig::windows::OpenRequest::Control(
                        tzt_rig::windows::control::Page::Overview,
                    ));
                    ctx.request_repaint();
                });
            }
            Ok(Box::new(app))
        }),
    )
    .expect("eframe");

    debug::append_debug_log(&dir, "shutdown: clean");
    runtime.shutdown_background();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Regression test for #199: `egui::Context::set_fonts` silently no-ops
    /// if the passed-in `FontDefinitions` compares equal to what's already
    /// active. `refresh_font_atlas_after_minimize` depends on
    /// `font_definitions_for_rebuild(true)` and `(false)` always differing —
    /// if a future edit collapses this back to a plain `default()` call (or
    /// otherwise makes the two toggle states identical), the periodic/
    /// minimize-triggered atlas rebuild becomes a dead no-op again, exactly
    /// as it silently was before this fix, with no test failure to catch it.
    #[test]
    fn font_definitions_for_rebuild_toggle_states_differ() {
        let off = TztRigApp::font_definitions_for_rebuild(false);
        let on = TztRigApp::font_definitions_for_rebuild(true);
        let scale = |defs: &egui::FontDefinitions| defs.font_data["Hack"].tweak.scale;
        assert_ne!(
            scale(&off),
            scale(&on),
            "the two toggle states must differ, or set_fonts's equality check \
             will silently suppress every rebuild"
        );
    }
}
