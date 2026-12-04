//! The live readings and the Control Center's state, as the app's windows
//! read them each frame: the latest sample, a minute of history for the
//! charts, the colours and the alert levels.

use crate::spark::Sparkline;
use crate::{brand, theme, PollStats};
use eframe::egui;
use std::sync::mpsc;
use tzt_core::control::{ControlEvent, ControlState};
use tzt_core::settings;

/// Per-component warn/crit thresholds used for colour coding. Most are °C;
/// `cpu_load`/`gpu_load`/`ram_load` are percentages (kept distinct from
/// `cpu`/`gpu`/`ram` since those are temperature thresholds — reusing them
/// for a usage % was an overlay-only inconsistency the main dashboard never
/// had: it colors RAM usage with a fixed color, and CPU/GPU load bars aren't
/// colored by threshold at all).
#[derive(Clone)]
pub struct PanelThresholds {
    pub cpu: (u8, u8),
    pub gpu: (u8, u8),
    pub cpu_load: (u8, u8),
    pub gpu_load: (u8, u8),
    pub ram_load: (u8, u8),
    pub disk_usage: (u8, u8),
    pub gpu_hotspot: (u8, u8),
    /// VRAM temperature; GDDR6X/GDDR7 throttle around 105-110 °C.
    pub gpu_mem: (u8, u8),
    pub ram: (u8, u8),
    pub disk: (u8, u8),
    pub mb: (u8, u8),
    pub battery: (u8, u8),
    pub battery_power: (u8, u8),
}

impl Default for PanelThresholds {
    fn default() -> Self {
        Self {
            cpu: (80, 90),
            gpu: (80, 90),
            cpu_load: (80, 95),
            gpu_load: (80, 95),
            ram_load: (80, 95),
            disk_usage: (75, 90),
            gpu_hotspot: (90, 105),
            gpu_mem: (90, 100),
            ram: (60, 70),
            disk: (50, 60),
            mb: (70, 90),
            battery: (20, 10),
            battery_power: (15, 25),
        }
    }
}

impl PanelThresholds {
    pub fn from_settings(s: &settings::Settings) -> Self {
        let get = |key: &str, default: (u8, u8)| -> (u8, u8) {
            s.thresholds.get(key).map_or(default, |t| {
                (t.warn.unwrap_or(default.0), t.crit.unwrap_or(default.1))
            })
        };
        let def = Self::default();
        Self {
            cpu: get("cpu", def.cpu),
            gpu: get("gpu", def.gpu),
            cpu_load: get("cpu_load", def.cpu_load),
            gpu_load: get("gpu_load", def.gpu_load),
            ram_load: get("ram_load", def.ram_load),
            disk_usage: get("disk_usage", def.disk_usage),
            gpu_hotspot: def.gpu_hotspot, // not user-configurable
            gpu_mem: def.gpu_mem,         // not user-configurable
            ram: get("ram", def.ram),
            disk: get("disk", def.disk),
            mb: def.mb, // not user-configurable
            battery: get("battery", def.battery),
            battery_power: get("battery_power", def.battery_power),
        }
    }
}

/// Owned runtime state: the telemetry and the Control Center's state.
pub struct Runtime {
    pub latest: PollStats,
    pub cpu_spark: Sparkline,
    pub gpu_spark: Sparkline,
    pub net_up_spark: Sparkline,
    pub net_dn_spark: Sparkline,
    pub textures: brand::Textures,
    pub app_theme: theme::AppTheme,
    pub thresholds: PanelThresholds,
    pub psu_watts: Option<u16>,
    /// Control Center state (#187).
    pub control: ControlState,
}

impl Runtime {
    pub fn new(ctx: &egui::Context, s: &settings::Settings) -> Self {
        crate::i18n::apply(ctx, s);
        crate::alerts::set_all(s.notifications);
        Self {
            latest: PollStats::default(),
            cpu_spark: Sparkline::new(60),
            gpu_spark: Sparkline::new(60),
            net_up_spark: Sparkline::new(60),
            net_dn_spark: Sparkline::new(60),
            textures: brand::Textures::load(ctx),
            app_theme: theme::AppTheme::from_key(&s.theme),
            thresholds: PanelThresholds::from_settings(s),
            psu_watts: s.psu_watts,
            control: ControlState::default(),
        }
    }

    /// Drain pending [`PollStats`] from `rx` into the history and `latest`.
    /// Returns `true` if at least one new sample arrived.
    pub fn drain(&mut self, rx: &mpsc::Receiver<PollStats>) -> bool {
        let mut changed = false;
        while let Ok(stats) = rx.try_recv() {
            self.cpu_spark.push(stats.cpu_load as f32);
            self.gpu_spark.push(stats.gpu_load.unwrap_or(0.0) as f32);
            self.net_up_spark.push(stats.net_up_mbps as f32);
            self.net_dn_spark.push(stats.net_down_mbps as f32);
            self.latest = stats;
            changed = true;
        }
        changed
    }

    /// Drain pending [`ControlEvent`]s from `rx`, folding each into
    /// `control`.
    pub fn drain_control(&mut self, rx: &mpsc::Receiver<ControlEvent>) -> bool {
        let mut changed = false;
        while let Ok(event) = rx.try_recv() {
            changed |= self.control.apply(event);
        }
        changed
    }

    /// Apply a new settings snapshot.
    pub fn apply_settings(&mut self, s: &settings::Settings) {
        self.app_theme = theme::AppTheme::from_key(&s.theme);
        self.thresholds = PanelThresholds::from_settings(s);
        self.psu_watts = s.psu_watts;
        crate::alerts::set_all(s.notifications);
    }
}
