//! The game overlay's own window (#183): rendering it each frame, and the
//! tray/hotkey toggles for showing it and for click-through.

use crate::TztRigApp;
use eframe::egui;
use tzt_core::{debug, settings};
use tzt_rig::geometry::{guard_panel_position, monitor_rect_by_index, overlay_anchor_position};
use tzt_rig::lock_ext::LockSafe;
use tzt_rig::overlay::{content_inset, draw_overlay, estimate_window_size, OverlayLook};
#[cfg(windows)]
use tzt_rig::win_opacity;

impl TztRigApp {
    /// Show/hide the overlay's own secondary viewport this frame, independent
    /// of `window_layer`/`floating_mode` — the whole point of the add-on
    /// design is that it coexists with whatever the main window is doing.
    /// Called unconditionally every frame; a no-op if `overlay_enabled` and
    /// `overlay_active` (last frame's shown-state) are both false.
    ///
    /// Mirrors `render_floating_panels`' per-viewport shape: size and anchor
    /// position are recomputed from current settings every shown frame (cheap
    /// pure functions) and simply passed into the `ViewportBuilder`, which
    /// egui diffs and only actually moves/resizes the OS window when the
    /// value changes — so a metric-list/layout/scale/anchor/margin edit is
    /// picked up live with no manual "did it change" bookkeeping needed.
    /// `"free"`-anchor position is the one exception: after the first shown
    /// frame of an activation it's OS-owned (via drag), matching floating
    /// panels' `panels_positioned` — re-sending it every frame would fight
    /// the OS and cause sub-pixel blur.
    pub(crate) fn render_overlay_viewport(&mut self, ctx: &egui::Context) {
        // "Only in full screen": shown while a game (or anything full
        // screen) is in front — checked each frame, a few Win32 reads.
        let fullscreen_only = self.current_settings.lock_safe().overlay_show_when == "fullscreen";
        #[cfg(windows)]
        let in_front = !fullscreen_only || tzt_rig::game_window::foreground_is_fullscreen();
        #[cfg(not(windows))]
        let in_front = !fullscreen_only;
        let want = self.overlay.enabled && in_front;
        if want {
            tzt_rig::counters::count("overlay wanted");
            tzt_rig::poll::looked();
        }
        if want && !self.overlay.active {
            self.overlay.active = true;
            self.overlay.positioned = false;
            // Fresh window each activation (the old one was destroyed on
            // hide) — force the resize-detection block below to treat this
            // activation's first size as "first ever" again, so it calls
            // `overlay_dcomp.start()` (which keeps the window hidden until
            // the reapply burst below settles — the user must never see the
            // transient DWM-redirection-bitmap white box, only the final,
            // correctly-composited frame) instead of being silently skipped
            // because a *previous* activation already recorded a size.
            self.overlay.last_size = None;
            // Same reasoning applies to the MousePassthrough guard below:
            // the new window starts out click-through-less (it's a brand
            // new HWND), but `overlay_click_through`'s logical value may be
            // unchanged from the last activation, so the "only send on
            // change" guard would otherwise skip resending it here — leaving
            // the new window stuck capturing mouse input.
            self.overlay.last_applied_click_through = None;
            self.overlay.capture_excluded = None;
            debug::log_debug(&self.dir, "overlay: showing");
        } else if !want && self.overlay.active {
            self.overlay.active = false;
            debug::log_debug(&self.dir, "overlay: hiding");
        }
        if !want {
            if let Some(island) = &self.island {
                island.set_zone(None);
            }
            return;
        }

        let accent = self.runtime.app_theme.accent;
        let (metrics, columns, anchor, margin, look, monitor_index, hide_from_capture, island_on) = {
            let s = self.current_settings.lock_safe();
            (
                s.overlay_metrics.clone(),
                s.overlay_columns.min(6) as usize,
                s.overlay_anchor.clone(),
                s.overlay_margin as f32,
                OverlayLook::from_settings(&s, accent),
                s.overlay_monitor,
                s.overlay_hide_from_capture,
                s.island_enabled,
            )
        };
        // The island: the overlay's background opens to show it, wherever
        // the overlay sits and whatever its shape.
        let island_on = island_on && look.background;
        #[cfg(windows)]
        let calm = !tzt_rig::game_window::foreground_is_fullscreen();
        #[cfg(not(windows))]
        let calm = true;
        let sc = look.scale.max(0.1);
        // A narrow overlay (one or two columns down the screen) keeps its
        // width: the island opens downwards (upwards at the bottom) and lays
        // its content out stacked, to the overlay's own width.
        let measured_now = estimate_window_size(ctx, &metrics, columns, &look);
        let inner_w = (measured_now.x - 2.0 * content_inset(&look).x) / sc;
        let narrow = (inner_w < 300.0).then_some(inner_w.max(120.0));
        let island_target = if island_on {
            self.island
                .get_or_insert_with(|| tzt_rig::island::Island::new(ctx))
                .update(ctx, calm, narrow)
        } else {
            egui::Vec2::ZERO
        };
        if island_target.y > 0.0 {
            self.overlay.island_size = island_target;
        }
        let island_open = ctx.animate_value_with_time(
            egui::Id::unique("island_open"),
            if island_target.y > 0.0 { 1.0 } else { 0.0 },
            0.22,
        );
        let island_hovered = island_on && self.island.as_ref().is_some_and(|i| i.hovered());

        let opacity = look.opacity;
        // At the top or bottom centre the window itself touches the screen
        // edge: the shape decides how far in it is drawn (overlay::EDGE_GAP),
        // and every shape keeps the numbers in the same place.
        let notch_flush = look.background && look.centered;
        let margin = if notch_flush { 0.0 } else { margin };
        let measured = measured_now;
        // With the island the window has room for it open; the room is
        // clear and lets clicks through while it is closed.
        let size = if island_on {
            match narrow {
                Some(w) => [
                    measured.x,
                    measured.y + (tzt_rig::island::Island::tallest(w) * sc).ceil(),
                ],
                None => [
                    measured
                        .x
                        .max((400.0 * sc + 2.0 * content_inset(&look).x).ceil()),
                    measured.y + (110.0 * sc).ceil(),
                ],
            }
        } else {
            [measured.x, measured.y]
        };
        if self.overlay.last_size != Some(size) {
            // Only the very first size (right after activation,
            // self.overlay.last_size still None) gets the full hide/burst
            // treatment. A later resize (e.g. dragging Scale) just resizes
            // silently, same as floating panels' later content-driven
            // resizes (#169) — confirmed by direct visual testing that the
            // DComp binding, once correctly established by the activation
            // burst, survives an ordinary resize without needing to be
            // re-applied every time. An earlier finding (from *before* this
            // session's hide/burst fix existed) had the white-box artifact
            // appearing right after changing Scale; that no longer holds now
            // that the underlying fix is actually correct. Scale is read
            // live here (no debounce) since a resize no longer re-triggers
            // any hide/reveal flicker for the debounce to guard against.
            let is_first_size = self.overlay.last_size.is_none();
            self.overlay.last_size = Some(size);
            if is_first_size {
                self.overlay.dcomp.start(self.dcomp_available);
            }
        }

        // Anchors to the primary monitor (origin at 0,0) — a game overlay's
        // whole purpose is sitting on the display the user is actually
        // looking at; `"free"` drag lets the user move it elsewhere.
        let monitor = monitor_rect_by_index(monitor_index).unwrap_or([0.0, 0.0, 1920.0, 1080.0]);
        let inset = content_inset(&look);
        let inset = [inset.x, inset.y];
        // The anchor maths keeps the *content* `margin` from the edge; a
        // flush notch wants the window itself against it.
        let anchor_inset = if notch_flush { [inset[0], 0.0] } else { inset };
        // A "free" position's content sits at window_origin + inset (top-left
        // aligned — see draw_overlay's h_align/content_layout for "free").
        // If the inset just changed (Background/Scale edited while already
        // dragged), shift the saved origin by the same delta and resend it
        // this frame so the content itself doesn't move — otherwise the
        // window would keep its old origin and the new padding would push
        // the content inward by the delta instead.
        let mut inset_compensated = false;
        if let (Some(prev), Some(pos)) = (self.overlay.last_content_inset, self.overlay.position) {
            if prev != inset {
                self.overlay.position =
                    Some([pos[0] - (inset[0] - prev[0]), pos[1] - (inset[1] - prev[1])]);
                inset_compensated = true;
            }
        }
        self.overlay.last_content_inset = Some(inset);
        let needs_position = !self.overlay.positioned;
        let pos: Option<[f32; 2]> = if anchor == "free" {
            if needs_position {
                let fallback =
                    overlay_anchor_position("top-center", margin, size, monitor, anchor_inset);
                Some(
                    self.overlay
                        .position
                        .map(|p| guard_panel_position(p, fallback))
                        .unwrap_or(fallback),
                )
            } else if inset_compensated {
                self.overlay.position
            } else {
                None // OS/drag owns it now — don't fight it by resending.
            }
        } else {
            // Non-"free" anchors are never user-dragged (drag always claims
            // "free" immediately, see below), so it's always safe — and
            // necessary, since a resize changes where the anchored corner
            // sits — to keep recomputing and applying this every frame.
            Some(overlay_anchor_position(
                &anchor,
                margin,
                size,
                monitor,
                anchor_inset,
            ))
        };
        if needs_position {
            self.overlay.positioned = true;
        }
        // A shape that hangs from the edge sits against it in a corner too.
        let flush_edge = look.background && look.drawn_shape().attached() && anchor != "free";
        let flush_y = |y: f32, h: f32, k: f32| {
            if !flush_edge {
                y
            } else if look.from_bottom {
                monitor[1] + monitor[3] - h * k
            } else {
                monitor[1]
            }
        };
        let pos = pos.map(|[x, y]| {
            [
                x,
                if anchor == "free" {
                    y
                } else {
                    flush_y(y, size[1], 1.0)
                },
            ]
        });

        // True per-pixel DComp transparency, without a CentralPanel wrapper.
        // Confirmed working (activation and live Scale-drag resize both stay
        // artifact-free) once paired with the hide/reapply-burst/reveal
        // sequence below — see `overlay_pending_reveal`'s doc for why that's
        // needed. If DComp is ever unavailable on a given system, the
        // `dcomp_available` branches throughout this function fall back to
        // whole-window opacity instead (see the `overlay-addon-wholewindow-fade`
        // tag for that fallback's history).
        let mut vp_builder = egui::ViewportBuilder::default()
            .with_title("VANTA \u{2014} Overlay")
            .with_inner_size(size)
            .with_decorations(false)
            // No DWM frame behind a transparent window (third_party/egui-winit).
            .with_has_shadow(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            // Never the window in front: the keyboard stays with the game
            // or the program under it.
            .with_active(false)
            .with_transparent(self.dcomp_available)
            // Held hidden until the reapply burst below settles, so the
            // very first frame the user ever sees is already correctly
            // per-pixel composited — see `DcompRevealBurst`'s doc.
            .with_visible(!self.overlay.dcomp.pending_reveal());
        if let Some([x, y]) = pos {
            vp_builder = vp_builder.with_position([x, y]);
        }

        let th = self.runtime.app_theme;
        let latest = &self.runtime.latest;
        let thresholds = &self.runtime.thresholds;
        // Pointed at, the island takes clicks; otherwise as set.
        let click_through = self.overlay.click_through && !island_hovered;
        let dcomp_available = self.dcomp_available;
        let grow = egui::vec2(
            self.overlay.island_size.x * sc * island_open,
            self.overlay.island_size.y * sc * island_open,
        );
        let mut island = if island_on {
            self.island.as_mut()
        } else {
            None
        };
        let mut zone: Option<[i32; 4]> = None;
        // The overlay's own hwnd stays hidden (`with_visible(false)`) for
        // most of the reveal burst below — invalidating a hidden window
        // doesn't reliably queue a dispatched WM_PAINT the way it does for a
        // visible one, so `force_repaint(hwnd)` alone left the burst mostly
        // stalled on the app's ~1 fps idle heartbeat instead of running at
        // "as fast as possible" (observed: revealing the overlay took
        // 3-5 s instead of a fraction of a second). The main window is
        // always visible, so forcing its repaint too reliably drives the
        // next `ui()` call regardless of the overlay's own visibility state.
        let main_hwnd = self.hwnd;
        let mut applied_click_through = self.overlay.last_applied_click_through;
        let mut capture_excluded = self.overlay.capture_excluded;
        let current_settings = self.current_settings.clone();
        let dir = self.dir.clone();
        let mut drag_pos: Option<[f32; 2]> = None;
        let dcomp = &mut self.overlay.dcomp;

        ctx.show_viewport_immediate(
            egui::ViewportId::from_hash_of("overlay"),
            vp_builder,
            |child_ui, _class| {
                tzt_rig::counters::count_input(child_ui.ctx(), "overlay");
                #[cfg(windows)]
                {
                    if dcomp_available {
                        let tick = dcomp.tick(
                            || win_opacity::find_hwnd("VANTA \u{2014} Overlay"),
                            dcomp_available,
                        );
                        if tick.just_started {
                            // Force a genuine size *change* (not just a style
                            // bit) — empirically, the swap chain only seems to
                            // pick up per-pixel-alpha support on an actual
                            // resize/reconfigure, not merely from
                            // WS_EX_NOREDIRECTIONBITMAP being set (which alone
                            // leaves a region of the surface stuck showing
                            // opaque white). Nudge to a different size now;
                            // the builder's real target `size` (sent every
                            // frame regardless) snaps it back next frame,
                            // triggering a second real reconfigure —
                            // mirroring exactly what manually dragging Scale
                            // down-then-up was observed to fix.
                            child_ui
                                .ctx()
                                .send_viewport_cmd(egui::ViewportCommand::InnerSize(
                                    egui::Vec2::new(size[0] + 2.0, size[1]),
                                ));
                        }
                        if tick.reapply_style {
                            win_opacity::set_no_redirection_bitmap(dcomp.hwnd());
                        }
                        if tick.force_repaint {
                            // A style/frame change alone doesn't reliably
                            // force DWM to recomposite the DComp visual at its
                            // new size — nudge a real repaint too, and force
                            // the next frame to arrive quickly rather than
                            // waiting for the app's normal ~1 Hz tick, so the
                            // whole burst actually lands within a fraction of
                            // a second. `force_repaint` no-ops on a 0 hwnd, so
                            // this is safe even while still waiting to find it.
                            win_opacity::force_repaint(dcomp.hwnd());
                            win_opacity::force_repaint(main_hwnd);
                            child_ui.ctx().request_repaint();
                        }
                        if tick.reveal {
                            // Burst settled (or the safety timeout hit) —
                            // reveal now instead of waiting for the builder
                            // diff on the next frame.
                            child_ui
                                .ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Visible(true));
                        }
                    } else {
                        let hwnd = win_opacity::find_hwnd("VANTA \u{2014} Overlay");
                        win_opacity::set_opacity(hwnd, opacity);
                    }
                }

                // Out of screenshots, recordings and streams (applied once
                // the window exists, and again when the setting changes).
                #[cfg(windows)]
                {
                    if capture_excluded != Some(hide_from_capture) {
                        let hwnd = win_opacity::find_hwnd("VANTA \u{2014} Overlay");
                        if tzt_rig::game_window::exclude_from_capture(hwnd, hide_from_capture) {
                            capture_excluded = Some(hide_from_capture);
                        }
                    }
                }

                // The one and only place MousePassthrough is sent for this
                // viewport: guarded so it's only dispatched on an actual change.
                if applied_click_through != Some(click_through) {
                    applied_click_through = Some(click_through);
                    child_ui
                        .ctx()
                        .send_viewport_cmd(egui::ViewportCommand::MousePassthrough(click_through));
                }

                // Monitors with different scaling make egui's logical
                // position land on the wrong screen (it converts with the
                // scale of the screen the window was on). The anchor is kept
                // in real pixels on the chosen screen instead.
                #[cfg(windows)]
                if anchor != "free" {
                    let vctx = child_ui.ctx();
                    let k = vctx.pixels_per_point();
                    let hwnd = win_opacity::find_hwnd("VANTA \u{2014} Overlay");
                    // The window's real size in pixels, as Windows has it.
                    let real = win_opacity::window_size(hwnd);
                    if let (Some([hx, hy]), Some([rw, rh])) = (win_opacity::window_pos(hwnd), real)
                    {
                        let (rw, rh) = (rw as f32, rh as f32);
                        let want = overlay_anchor_position(
                            &anchor,
                            margin * k,
                            [rw, rh],
                            monitor,
                            [anchor_inset[0] * k, anchor_inset[1] * k],
                        );
                        let want = [want[0], flush_y(want[1], rh, 1.0)];
                        let have = [hx as f32, hy as f32];
                        if (want[0] - have[0]).abs() > 1.5 || (want[1] - have[1]).abs() > 1.5 {
                            win_opacity::move_window(
                                hwnd,
                                want[0].round() as i32,
                                want[1].round() as i32,
                            );
                        }
                    }
                }
                let resp = draw_overlay(
                    child_ui, &th, latest, thresholds, &metrics, columns, &anchor, &look, grow,
                );
                if let Some(island) = island.as_deref_mut() {
                    if let Some(body) = resp.body {
                        island.draw(child_ui, body, island_open, sc, look.text);
                    }
                    // Where pointing opens it, in screen pixels: the notch,
                    // and once open all of it with a little room around.
                    let vctx = child_ui.ctx();
                    if let Some(outer) = vctx.input(|i| i.viewport().outer_rect) {
                        let ppp = vctx.pixels_per_point();
                        let r = if island_hovered {
                            resp.rect.expand(14.0)
                        } else {
                            resp.rect.expand2(egui::vec2(2.0, 0.0))
                        };
                        let r = r.translate(outer.min.to_vec2());
                        zone = calm.then(|| {
                            [
                                (r.left() * ppp) as i32,
                                (r.top() * ppp) as i32 - 2,
                                (r.right() * ppp) as i32,
                                (r.bottom() * ppp) as i32,
                            ]
                        });
                    }
                }

                // Always draggable when unlocked, regardless of the configured
                // anchor — matching every other draggable element in this app
                // (no separate "enable dragging" mode to find first). Starting
                // a drag claims free positioning immediately (persisted right
                // away) so the anchor logic above doesn't fight the drag by
                // recomputing the anchored position next frame.
                // While the island is open the pointer is for its buttons:
                // a click there must never pull the overlay out of place.
                if !click_through && !island_hovered {
                    if resp.response.drag_started() && anchor != "free" {
                        let mut s = current_settings.lock_safe();
                        s.overlay_anchor = "free".to_string();
                        if let Err(e) = settings::persist_settings(&dir, &s) {
                            debug::log_error(&dir, &format!("settings: persist failed — {e}"));
                        }
                    }
                    if resp.response.drag_started() {
                        child_ui
                            .ctx()
                            .send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    }
                    // Only track/persist position while an actual drag is in
                    // progress or just finished — reading the window's current
                    // position on every ordinary frame would otherwise overwrite
                    // a saved free-drag position whenever a non-"free" anchor
                    // moves the window on its own (a margin change, etc.).
                    if resp.response.dragged() || resp.response.drag_stopped() {
                        if let Some(outer) = child_ui.ctx().input(|i| i.viewport().outer_rect) {
                            drag_pos = Some([outer.left().round(), outer.top().round()]);
                        }
                    }
                }
            },
        );

        if let Some(island) = &self.island {
            island.set_zone(if island_on { zone } else { None });
        }
        self.overlay.last_applied_click_through = applied_click_through;
        self.overlay.capture_excluded = capture_excluded;
        if let Some(pos) = drag_pos {
            if self.overlay.position != Some(pos) {
                self.overlay.position = Some(pos);
                self.overlay.position_dirty = true;
            }
        }
        if self.overlay.position_dirty {
            self.overlay.position_dirty = false;
            if let Some([x, y]) = self.overlay.position {
                let mut s = self.current_settings.lock_safe();
                s.overlay_position = Some([x.round() as i32, y.round() as i32]);
                self.persist_settings_logged(&s);
            }
        }
    }

    /// Flips `overlay_click_through`, persists it immediately, and updates
    /// the tray row's label/icon. Shared by the tray's "Lock/Unlock Overlay"
    /// row and the global hotkey (`hotkey.rs`) — both are just different
    /// triggers for the same action.
    pub(crate) fn toggle_overlay_lock(&mut self) {
        let mut s = self.current_settings.lock_safe();
        s.overlay_click_through = !s.overlay_click_through;
        self.overlay.click_through = s.overlay_click_through;
        self.persist_settings_logged(&s);
        drop(s);
        self.tray.set_overlay_lock(self.overlay.click_through);
    }

    /// Flips `overlay_enabled` and persists it — i.e. show/hide the overlay
    /// itself, the way a game-overlay hotkey is expected to work (distinct
    /// from `toggle_overlay_lock`, which only locks/unlocks click-through on
    /// an already-visible overlay). Shared by the tray's "Toggle Overlay
    /// Mode" row and the global hotkey. The overlay is an add-on window, so
    /// the main window's mode is left as it is.
    pub(crate) fn toggle_overlay_mode(&mut self) {
        let mut s = self.current_settings.lock_safe();
        s.overlay_enabled = !s.overlay_enabled;
        self.overlay.enabled = s.overlay_enabled;
        self.persist_settings_logged(&s);
        // `render_overlay_viewport` (called every frame) picks up the change
        // on the next frame and shows/hides the overlay's own viewport —
        // independent of window_layer/floating_mode, so nothing else here
        // needs to change.
    }
}
