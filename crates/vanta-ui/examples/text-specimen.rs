//! The type scale in the UI's typography (the bundled fonts at first),
//! English beside Arabic: `cargo run -p vanta-ui --example text-specimen`.
//! F changes the font (bundled, Thmanyah if installed, Segoe UI) and D the
//! digits, while it shows (`03` F3.3). With `--shot <file.bmp>` the window
//! opens off every screen, is captured with its frame and closes; with
//! `--live <folder>` it is captured three times in one run: as it opens,
//! after the font and digits change, and after they change back
//! (`1-…`, `2-…`, `3-…`). `--light` draws the light theme.

#[path = "../tests/common/mod.rs"]
mod common;

use std::rc::Rc;
use std::time::Duration;

use vanta_ui::input::Event;
use vanta_ui::layout::Direction;
use vanta_ui::surface::d2d;
use vanta_ui::text::{Digits, Para, Style, Text, TextLayout, UiFont};
use vanta_ui::tokens::{space, Theme, LINE_SUBTLE, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY};
use vanta_ui::{Ui, Window, WindowOptions};
use windows::core::Result;
use windows::Foundation::Size;
use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows_numerics::Vector2;

const SIZE: Size = Size {
    Width: 760.0,
    Height: 640.0,
};

/// The specimen of the text test: Arabic, English, digits, brackets, and
/// a space between two short Arabic words.
const SPECIMEN: &str = "لا بد من VANTA (2026) [نسخة 2]";

/// A row: its style, its English and its Arabic.
const ROWS: [(Style, &str, &str); 7] = [
    (Style::DISPLAY, "Display 28/34", "عنوان الصفحة"),
    (Style::TITLE, "Title 18/24", "عنوان القسم والنافذة"),
    (
        Style::BODY,
        "Body 14/20, the default",
        "النص العادي في كل مكان",
    ),
    (
        Style::BODY_STRONG,
        "Body strong 14/20, labels",
        "تسميات الصفوف والأزرار",
    ),
    (
        Style::CAPTION,
        "Caption 12/16, descriptions",
        "وصف قصير تحت التسمية",
    ),
    (Style::MICRO, "MICRO 11/14 BADGE", "شارة صغيرة"),
    (Style::TITLE.number(), "0123456789 144 fps", "0123456789"),
];

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let shot = args.iter().skip_while(|a| *a != "--shot").nth(1).cloned();
    let theme = if args.iter().any(|a| a == "--light") {
        Theme::Light
    } else {
        Theme::Dark
    };
    let live = args.iter().skip_while(|a| *a != "--live").nth(1).cloned();
    let quiet = shot.is_some() || live.is_some();
    let ui = Ui::new()?;
    let text = Text::new()?;
    let window = Window::new(
        &ui,
        &WindowOptions {
            title: "vanta-ui text",
            size: (SIZE.Width, SIZE.Height),
            position: quiet.then(common::offscreen),
            quiet,
            theme,
            title_bar: None,
            scale: None,
            ..WindowOptions::default()
        },
    )?;
    let painted = Rc::clone(&text);
    let page = Rc::new(ui.surfaces().create(
        SIZE,
        window.scale(),
        Box::new(move |ctx, size| paint(&painted, theme, ctx, size)),
    )?);
    let sprite = ui.compositor().CreateSpriteVisual()?;
    sprite.SetBrush(page.brush())?;
    sprite.SetSize(Vector2 {
        X: SIZE.Width,
        Y: SIZE.Height,
    })?;
    window.root().Children()?.InsertAtTop(&sprite)?;
    let resized = Rc::clone(&page);
    window.set_layout(move |w| {
        let _ = resized.resize(SIZE, w.scale());
    });
    let quit = Rc::clone(&ui);
    window.on_closed(move || quit.quit());
    // The fonts F steps through: the bundled ones, Thmanyah when it is
    // installed, and Segoe UI (every Windows has it).
    let mut fonts = vec![UiFont::Bundled];
    fonts.extend(text.fonts().thmanyah().map(UiFont::Installed));
    fonts.extend(
        text.fonts()
            .find_installed("Segoe UI")
            .map(UiFont::Installed),
    );
    let keys = (Rc::clone(&text), Rc::clone(&page), fonts.clone());
    window.on_input(move |_, event| {
        let (text, page, fonts) = &keys;
        let (font, digits) = (text.font(), text.digits());
        let changed = match event {
            Event::Char(None, 'f' | 'F') => {
                let at = fonts.iter().position(|f| *f == font).unwrap_or(0);
                text.set_typography(&fonts[(at + 1) % fonts.len()], digits)
            }
            Event::Char(None, 'd' | 'D') => text.set_typography(&font, other(digits)),
            _ => Ok(false),
        };
        if changed.unwrap_or(false) {
            let _ = page.paint();
        }
    });
    if let Some(dir) = live {
        let other_font = fonts.get(1).cloned().unwrap_or_default();
        let steps = [
            (UiFont::Bundled, Digits::Latin),
            (other_font, Digits::ArabicIndic),
            (UiFont::Bundled, Digits::Latin),
        ];
        for (n, (font, digits)) in steps.iter().enumerate() {
            if text.set_typography(font, *digits)? {
                page.paint()?;
            }
            ui.run_until(|| false, Duration::from_millis(600))?;
            let image = common::capture(window.hwnd().expect("open"), false)?;
            let path = format!("{dir}/{}-{}.bmp", n + 1, name(font, *digits));
            std::fs::write(&path, image.bmp()).expect("write the capture");
            println!("{path}");
        }
        return Ok(());
    }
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

/// The other digits.
fn other(digits: Digits) -> Digits {
    if digits == Digits::ArabicIndic {
        Digits::Latin
    } else {
        Digits::ArabicIndic
    }
}

/// A typography as a file name says it.
fn name(font: &UiFont, digits: Digits) -> String {
    let font = match font {
        UiFont::Bundled => "bundled".to_owned(),
        UiFont::Installed(f) => f.to_lowercase().replace(' ', "-"),
    };
    let digits = if digits == Digits::ArabicIndic {
        "arabic-indic"
    } else {
        "latin"
    };
    format!("{font}-{digits}")
}

fn paint(text: &Text, theme: Theme, ctx: &ID2D1DeviceContext, size: Size) -> Result<()> {
    let gutter = space::PAGE_GUTTER;
    let column = (size.Width - 3.0 * gutter) / 2.0;
    let (left, right) = (gutter, 2.0 * gutter + column);
    let ltr = Para::new(Direction::Ltr);
    let rtl = Para::new(Direction::Rtl);
    let mut y = gutter;
    for (style, english, arabic) in ROWS {
        let colour = if style == Style::CAPTION {
            TEXT_SECONDARY
        } else {
            TEXT_PRIMARY
        };
        let a = text.layout(english, style, ltr, column)?;
        let b = text.layout(arabic, style, rtl, column)?;
        boxed(ctx, &a, left, y, column, theme)?;
        boxed(ctx, &b, right, y, column, theme)?;
        a.draw(ctx, left, y, colour.get(theme))?;
        b.draw(ctx, right, y, colour.get(theme))?;
        y += a.size().h.max(b.size().h) + space::SCALE[3];
    }
    y += space::SCALE[4];
    let specimen = text.layout(SPECIMEN, Style::BODY, rtl, 2.0 * column + gutter)?;
    boxed(ctx, &specimen, left, y, 2.0 * column + gutter, theme)?;
    specimen.draw(ctx, left, y, TEXT_PRIMARY.get(theme))?;
    y += specimen.size().h + space::SCALE[5];
    let long_en = "Cut with an ellipsis where a single line does not fit the width it is given";
    let long_ar = "يُقص السطر الواحد بثلاث نقاط حين لا يتسع للعرض المتاح له في الصف";
    let a = text.layout(long_en, Style::BODY, ltr.single_line(), column)?;
    let b = text.layout(long_ar, Style::BODY, rtl.single_line(), column)?;
    boxed(ctx, &a, left, y, column, theme)?;
    boxed(ctx, &b, right, y, column, theme)?;
    a.draw(ctx, left, y, TEXT_TERTIARY.get(theme))?;
    b.draw(ctx, right, y, TEXT_TERTIARY.get(theme))?;
    y += a.size().h.max(b.size().h) + space::SCALE[3];
    let a = text.layout(long_en, Style::CAPTION, ltr.max_lines(2), column * 0.6)?;
    let b = text.layout(long_ar, Style::CAPTION, rtl.max_lines(2), column * 0.6)?;
    boxed(ctx, &a, left, y, column * 0.6, theme)?;
    boxed(ctx, &b, right + column * 0.4, y, column * 0.6, theme)?;
    a.draw(ctx, left, y, TEXT_SECONDARY.get(theme))?;
    b.draw(ctx, right + column * 0.4, y, TEXT_SECONDARY.get(theme))?;
    y += a.size().h.max(b.size().h) + space::SCALE[5];
    // What it is set in now, as the keys change it.
    let font = match text.font() {
        UiFont::Bundled => "bundled fonts".to_owned(),
        UiFont::Installed(f) => f,
    };
    let digits = match text.digits() {
        Digits::ArabicIndic => "Arabic-Indic digits",
        _ => "Latin digits",
    };
    let now = format!("{font} · {digits} · F: font, D: digits");
    let line = text.layout(
        &now,
        Style::CAPTION,
        ltr.digits(Digits::Latin),
        2.0 * column + gutter,
    )?;
    line.draw(ctx, left, y, TEXT_TERTIARY.get(theme))?;
    Ok(())
}

/// Outlines the box a layout fills (`width` wide, its lines tall).
fn boxed(
    ctx: &ID2D1DeviceContext,
    layout: &TextLayout,
    x: f32,
    y: f32,
    width: f32,
    theme: Theme,
) -> Result<()> {
    // SAFETY: Direct2D calls on a context in BeginDraw.
    #[allow(unsafe_code)]
    unsafe {
        let brush = ctx.CreateSolidColorBrush(&d2d(LINE_SUBTLE.get(theme)), None)?;
        let r = D2D_RECT_F {
            left: x + 0.5,
            top: y + 0.5,
            right: x + width - 0.5,
            bottom: y + layout.size().h - 0.5,
        };
        ctx.DrawRectangle(&r, &brush, 1.0, None);
    }
    Ok(())
}
