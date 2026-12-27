//! A window with a rounded card: `cargo run -p vanta-ui --example card`.
//! With `--shot <file.bmp>` the window opens off every screen, is captured
//! with its frame and closes.

#[path = "../tests/common/mod.rs"]
mod common;

use std::time::Duration;

use vanta_ui::tokens::Theme;
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::Result;
use windows::Foundation::Size;
use windows_numerics::{Vector2, Vector3};

const CARD: Size = Size {
    Width: 360.0,
    Height: 220.0,
};

fn main() -> Result<()> {
    let shot = std::env::args().skip_while(|a| a != "--shot").nth(1);
    let ui = Ui::new()?;
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui",
            size: (560.0, 380.0),
            position: shot.as_ref().map(|_| common::offscreen()),
            quiet: shot.is_some(),
            theme: Theme::Dark,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )?;
    let card = ui
        .surfaces()
        .create(CARD, window.scale(), common::card(Theme::Dark))?;
    let sprite = ui.compositor().CreateSpriteVisual()?;
    sprite.SetBrush(card.brush())?;
    window.root().Children()?.InsertAtTop(&sprite)?;
    window.set_layout(move |w| {
        let (width, height) = w.size();
        let _ = card.resize(CARD, w.scale());
        let _ = sprite.SetSize(Vector2 {
            X: CARD.Width,
            Y: CARD.Height,
        });
        let _ = sprite.SetOffset(Vector3 {
            X: ((width - CARD.Width) / 2.0).round(),
            Y: ((height - CARD.Height) / 2.0).round(),
            Z: 0.0,
        });
    });
    let quit = std::rc::Rc::clone(&ui);
    window.on_closed(move || quit.quit());
    if let Some(path) = shot {
        ui.run_until(|| false, Duration::from_millis(600))?;
        let image = common::capture(window.hwnd().expect("open"), false)?;
        std::fs::write(&path, image.bmp()).expect("write the capture");
        println!(
            "{path}: {}×{} at scale {}",
            image.width,
            image.height,
            window.scale()
        );
        return Ok(());
    }
    ui.run()
}
