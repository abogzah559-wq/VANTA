//! Start-up steps of `main()` that only compute or configure — no threads
//! or tasks are started here.

use eframe::egui;
use std::path::Path;
use tzt_core::debug;
use tzt_rig::gpu_guard::render_power_preference;
use tzt_rig::tray::load_app_icon;
#[cfg(windows)]
use tzt_rig::win32_dark_mode;

/// Starts this session's debug log (the previous one is kept as
/// `vanta-debug-prev.log`) and logs every panic to it.
pub(crate) fn init_logging(dir: &Path) {
    debug::reset_debug_log(dir);
    debug::install_panic_logger(dir);
    debug::append_debug_log(dir, "vanta starting");
    debug::append_debug_log(dir, &format!("settings dir: {}", dir.display()));

    #[cfg(windows)]
    {
        let dark = win32_dark_mode::is_system_dark_mode();
        debug::log_debug(dir, &format!("os_dark_mode: {dark}"));
    }
}

/// The main window's initial inner size and position: the profile width,
/// a content-fit height (or the monitor height in fullscreen), on the
/// monitor matching the profile — or at the pinned position when that is
/// still on-screen.
pub(crate) fn probe_dcomp(runtime: &tokio::runtime::Runtime) -> bool {
    runtime.block_on(async {
        let probe_instance = eframe::wgpu::Instance::new(eframe::wgpu::InstanceDescriptor {
            backends: eframe::wgpu::Backends::DX12,
            ..eframe::wgpu::InstanceDescriptor::new_without_display_handle()
        });
        !probe_instance
            .enumerate_adapters(eframe::wgpu::Backends::DX12)
            .await
            .is_empty()
    })
}

/// The main window's viewport and wgpu setup: a DirectComposition swap
/// chain with per-pixel alpha when a DX12 adapter exists, otherwise the
/// default opaque one.
pub(crate) fn native_options(dcomp_available: bool) -> eframe::NativeOptions {
    // The host window: tiny, off-screen, out of the taskbar. The windows
    // people see are its children (the app window, the overlay, the tray
    // card).
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(tzt_rig::HOST_TITLE)
        .with_icon(load_app_icon())
        .with_inner_size([1.0, 1.0])
        .with_position([-32000.0, -32000.0])
        .with_decorations(false)
        // No DWM frame behind a transparent window (third_party/egui-winit).
        .with_has_shadow(false)
        // Never the window in front: it is not seen, and the keyboard must
        // stay with what the user was doing (a game closing hands the
        // front back to the window that had it before).
        .with_active(false)
        .with_taskbar(false);

    let wgpu_options = if dcomp_available {
        // Needed for egui-wgpu's alpha-mode picker to select a transparent
        // CompositeAlphaMode; the actual per-pixel compositing is provided by
        // the DComp swap chain configured below plus
        // `win_opacity::set_no_redirection_bitmap` (issue #101, using the
        // technique proven in #131/#168). Floating panels and secondary
        // dialog viewports (Settings/About/Status/Updater) deliberately do
        // NOT set this, so they stay fully opaque.
        viewport = viewport.with_transparent(true);
        // Force the DX12 backend with a DirectComposition-backed swap chain
        // (`DxgiFromVisual`), giving the main window real per-pixel alpha
        // instead of DWM's normal opaque flip-model swap chain — see issue
        // #101 and `docs/architecture.md`.
        eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
                eframe::egui_wgpu::WgpuSetupCreateNew {
                    instance_descriptor: eframe::wgpu::InstanceDescriptor {
                        backends: eframe::wgpu::Backends::DX12,
                        backend_options: eframe::wgpu::BackendOptions {
                            dx12: eframe::wgpu::Dx12BackendOptions {
                                presentation_system:
                                    eframe::wgpu::Dx12SwapchainKind::DxgiFromVisual,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        ..eframe::wgpu::InstanceDescriptor::new_without_display_handle()
                    },
                    power_preference: render_power_preference(),
                    ..eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle()
                },
            ),
            ..Default::default()
        }
    } else {
        // No DX12 adapter — default backend selection, opaque swap chain.
        // Opacity falls back to WS_EX_LAYERED (see `TztRigApp::clear_color`
        // and the `win_opacity::set_opacity` call sites gated on this flag).
        eframe::egui_wgpu::WgpuConfiguration {
            wgpu_setup: eframe::egui_wgpu::WgpuSetup::CreateNew(
                eframe::egui_wgpu::WgpuSetupCreateNew {
                    power_preference: render_power_preference(),
                    ..eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle()
                },
            ),
            ..Default::default()
        }
    };

    eframe::NativeOptions {
        viewport,
        wgpu_options,
        ..Default::default()
    }
}
