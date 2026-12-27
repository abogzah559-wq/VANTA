//! What the graphics stack costs in memory, with the device on the GPU or
//! on WARP (software):
//! `cargo run --release -p vanta-ui --example device-cost -- hardware|warp`.
//! Each kind runs in its own process; the window stays off every screen.
#![allow(unsafe_code)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::time::Duration;

use vanta_ui::device::{self, MakeD3d};
use vanta_ui::tokens::Theme;
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::Result;
use windows::Foundation::Size;
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows_numerics::{Vector2, Vector3};

/// Working set and private bytes, MB.
fn memory() -> (f64, f64) {
    let mut c = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the structure's size is set and it begins with the fields of
    // PROCESS_MEMORY_COUNTERS.
    unsafe {
        let _ = GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&raw mut c).cast::<PROCESS_MEMORY_COUNTERS>(),
            c.cb,
        );
    }
    let mb = |b: usize| b as f64 / 1_048_576.0;
    (mb(c.WorkingSetSize), mb(c.PrivateUsage))
}

fn main() -> Result<()> {
    let kind = std::env::args().nth(1).unwrap_or_else(|| "hardware".into());
    let line = |stage: &str| {
        let (ws, private) = memory();
        println!("{kind:<9} {stage:<26} working set {ws:>6.1} MB   private {private:>6.1} MB");
    };
    line("start");
    let make: MakeD3d = if kind == "warp" {
        Box::new(device::warp_d3d)
    } else {
        Box::new(device::hardware_d3d)
    };
    let ui = Ui::with(make)?;
    line("compositor and device");
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "device-cost",
            size: (1200.0, 800.0),
            position: Some(common::offscreen()),
            quiet: true,
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )?;
    ui.run_until(|| false, Duration::from_millis(500))?;
    line("one 1200×800 window");
    let card = Size {
        Width: 360.0,
        Height: 220.0,
    };
    let mut keep = Vec::new();
    for i in 0..12 {
        let surface = ui
            .surfaces()
            .create(card, window.scale(), common::card(Theme::Dark))?;
        let sprite = ui.compositor().CreateSpriteVisual()?;
        sprite.SetBrush(surface.brush())?;
        sprite.SetSize(Vector2 {
            X: card.Width,
            Y: card.Height,
        })?;
        sprite.SetOffset(Vector3 {
            X: 20.0 + (i % 3) as f32 * 380.0,
            Y: 20.0 + (i / 3) as f32 * 240.0,
            Z: 0.0,
        })?;
        window.root().Children()?.InsertAtTop(&sprite)?;
        keep.push((surface, sprite));
    }
    ui.run_until(|| false, Duration::from_millis(1000))?;
    line("12 painted cards");
    let painted = ui.surfaces().redraws();
    ui.run_until(|| false, Duration::from_secs(3))?;
    line("3 s at rest");
    println!(
        "{kind:<9} paints during the 3 s at rest: {}",
        ui.surfaces().redraws() - painted
    );
    Ok(())
}
