//! Applying changed settings to the running app.

use crate::TztRigApp;
use eframe::egui;
use std::sync::atomic::Ordering;
use tzt_rig::lock_ext::LockSafe;

impl TztRigApp {
    /// Applies the settings flagged through `settings_reload` (the app
    /// window saves every change at once): colours, alert levels, language,
    /// the overlay's switches, the GPU and the shortcuts.
    pub(crate) fn apply_reloaded_settings(&mut self, ctx: &egui::Context) {
        if !self.settings_reload.swap(false, Ordering::Relaxed) {
            return;
        }
        let s = self.current_settings.lock_safe();
        self.runtime.apply_settings(&s);
        tzt_rig::i18n::apply(ctx, &s);
        self.overlay.click_through = s.overlay_click_through;
        self.overlay.enabled = s.overlay_enabled;
        self.tray.set_notifications(s.notifications);
        let preferred_gpu = s.preferred_gpu.clone();
        // Shortcuts (#569): a no-op when they didn't change.
        #[cfg(windows)]
        tzt_rig::hotkey::apply(&s.shortcuts);
        drop(s);
        self.apply_preferred_gpu(preferred_gpu);
    }
}
