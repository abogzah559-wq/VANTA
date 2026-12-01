//! Reveal for the small see-through windows (the notice, the capture
//! panel): they are created hidden, given real per-pixel transparency, and
//! only then shown, so DWM's blank (white) surface is never seen.
//!
//! The same steps as the overlay's (see `tzt_rig::dcomp_burst`): a real
//! resize, the style bit applied while it settles, fast repaints, then
//! the window is shown with DWM's own show/hide animation turned off.

use eframe::egui;
use tzt_rig::dcomp_burst::DcompRevealBurst;

#[derive(Default)]
pub(crate) struct Reveal {
    burst: DcompRevealBurst,
    /// The nudge was sent last frame: put the real size back now.
    snap_back: bool,
    /// The window was shown; its DWM animations are off.
    shown: bool,
}

impl Reveal {
    /// A new window is about to be made.
    pub(crate) fn start(&mut self, dcomp: bool) {
        self.burst.start(dcomp);
        self.snap_back = false;
        self.shown = false;
    }

    /// Whether the window must stay hidden this frame.
    pub(crate) fn hidden(&self) -> bool {
        self.burst.pending_reveal()
    }

    /// One frame of the reveal. `vctx` is the window's own context, `size`
    /// its size in points, `main_hwnd` the always-visible host window.
    #[cfg_attr(not(windows), allow(unused_variables))]
    pub(crate) fn tick(
        &mut self,
        vctx: &egui::Context,
        title: &str,
        size: egui::Vec2,
        dcomp: bool,
        main_hwnd: isize,
    ) {
        #[cfg(windows)]
        {
            use tzt_rig::win_opacity;
            if self.snap_back {
                self.snap_back = false;
                vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            }
            let t = self.burst.tick(|| win_opacity::find_hwnd(title), dcomp);
            if t.just_started {
                // Only a real size change makes the swap chain take
                // per-pixel alpha; the real size goes back next frame.
                vctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                    size + egui::vec2(2.0, 0.0),
                ));
                self.snap_back = true;
            }
            if t.reapply_style {
                win_opacity::set_no_redirection_bitmap(self.burst.hwnd());
            }
            if t.force_repaint {
                win_opacity::force_repaint(self.burst.hwnd());
                win_opacity::force_repaint(main_hwnd);
                vctx.request_repaint();
            }
            if t.reveal {
                win_opacity::disable_dwm_transitions(self.burst.hwnd());
                vctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                self.shown = true;
            }
            if !self.shown && !dcomp {
                // No DComp: nothing to wait for.
                let hwnd = win_opacity::find_hwnd(title);
                win_opacity::disable_dwm_transitions(hwnd);
                self.shown = true;
            }
        }
    }
}
