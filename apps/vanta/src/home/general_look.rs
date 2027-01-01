//! General's first two groups (`07` P8): the language and "Start with
//! Windows" ([`super::starts`]), and Appearance (light or dark, the accent,
//! the window's material, its size, the font and the digits). Each change
//! is saved and shown at once
//! ([`super::appearance`], [`super::App::set_language`],
//! [`super::App::set_typography`]).
//!
//! A change that builds the window again runs once the press that made it
//! has been handled; the control with the keyboard keeps it.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_core::bar_look::{Glass, Rgb};
use vanta_core::clock::Font;
use vanta_core::settings::Settings;
use vanta_ui::glass::{Glass as Backing, State as GlassState};
use vanta_ui::layout::{Align, Kind, NodeId, Props, Stack};
use vanta_ui::text::{Style, UiFont};
use vanta_ui::tokens::{space, Color, ACCENT_DEFAULT, ACCENT_PRESETS, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::{ColorPicker, ColorSwatchRow, PickerWords};
use vanta_ui::widgets::dialog::Dialog;
use vanta_ui::widgets::field::{Level, Note};
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::{Context, Widget};
use vanta_ui::window::{WeakWindow, Window};
use vanta_ui::Ui;
use windows::core::Result;

use super::aesthetics_clock::Fonts;
use super::aesthetics_look::GLASSES;
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use super::{appearance, bar_parts};
use crate::i18n::{arabic, tr, trf};

/// The languages: Windows' first, then each in its own words.
const LANGUAGES: [&str; 3] = ["auto", "ar", "en"];
const LANGUAGE_NAMES: [&str; 2] = ["العربية", "English"];

pub(super) const MODES: [(&str, &str); 3] =
    [("auto", "Automatic"), ("light", "Light"), ("dark", "Dark")];

/// Movement: Windows' choice, or VANTA's own.
const MOTIONS: [(&str, &str); 3] = [("windows", "Follow Windows"), ("on", "On"), ("off", "Off")];

const DIGITS: [(&str, &str); 2] = [("latin", "Latin"), ("arabic-indic", "Arabic-Indic")];

/// The sizes offered, per cent (`02` §12: 85 to 150).
const SIZES: [u32; 6] = [85, 90, 100, 110, 125, 150];

/// The accents' names, in [`ACCENT_PRESETS`]' order.
pub(super) const ACCENTS: [&str; 7] =
    ["Violet", "Blue", "Teal", "Green", "Amber", "Orange", "Pink"];

/// The width of the dialog's colour picker: its words' in English.
const PICKER: f32 = 360.0;

/// The dialog's button that takes the colour.
const USE: usize = 1;

#[derive(Default)]
struct State {
    ui: Weak<Ui>,
    window: Option<WeakWindow>,
    /// What takes the keyboard in each control, in the page's order.
    controls: Vec<Vec<NodeId>>,
    /// The control, and which of its parts, that had the keyboard when the
    /// window was built again.
    back: Option<(usize, usize)>,
    /// The window's material (the page keeps it).
    material: Weak<Material>,
    /// The UI's glass whose changes that row follows.
    followed: Weak<Backing>,
}

/// The window's material: its row says when Windows shows no glass.
struct Material {
    cx: Rc<Context>,
    row: SettingRow,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

/// The window was built: the control that had the keyboard has it again.
pub fn wire(window: &Window) {
    let node = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.window = Some(window.downgrade());
        let (control, part) = s.back.take()?;
        s.controls.get(control)?.get(part).copied()
    });
    if node.is_some() {
        window.focus(node, None);
    }
}

/// Where the keyboard is among the controls, before they are built again.
fn at_keyboard() -> Option<(usize, usize)> {
    STATE.with(|s| {
        let s = s.borrow();
        let on = s.window.as_ref()?.upgrade()?.focused()?;
        s.controls.iter().enumerate().find_map(|(i, parts)| {
            let part = parts.iter().position(|n| *n == on)?;
            Some((i, part))
        })
    })
}

/// Runs `f`, which builds the window again, once what runs now is done.
fn later(f: impl FnOnce() + 'static) {
    let Some(ui) = STATE.with(|s| s.borrow().ui.upgrade()) else {
        return;
    };
    if let Err(e) = ui.after(std::time::Duration::ZERO, f) {
        crate::log::error("general", &e);
    }
}

fn stored() -> Settings {
    vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default()
}

/// The font `stored` (`ui_font`) is drawn in, as the select offers it.
fn font_of(stored: &str, fonts: &vanta_ui::text::Fonts) -> Font {
    match super::typography::font(stored, fonts) {
        UiFont::Bundled => Font::Bundled,
        UiFont::Installed(_) if stored.trim().eq_ignore_ascii_case("thmanyah") => Font::Thmanyah,
        UiFont::Installed(name) => Font::Installed(name),
    }
}

fn font_stored(font: Font) -> String {
    match font {
        Font::Bundled => String::new(),
        Font::Thmanyah => "thmanyah".to_owned(),
        Font::Installed(name) => name,
    }
}

fn rgb(c: Color) -> Rgb {
    [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// The swatch `accent` is, when it is one of them; none is the violet.
pub(super) fn swatch_of(accent: Option<Rgb>) -> Option<usize> {
    match accent {
        None => Some(0),
        Some(c) => ACCENT_PRESETS.iter().position(|p| rgb(*p) == c),
    }
}

/// The accent swatch `i` stands for.
pub(super) fn accent_of(i: usize) -> Option<Rgb> {
    match i {
        0 => None,
        i => ACCENT_PRESETS.get(i).map(|c| rgb(*c)),
    }
}

/// The size offered nearest to `scale`.
fn size_at(scale: f64) -> usize {
    let percent = f64::from(vanta_core::settings::interface_scale(scale)) * 100.0;
    (0..SIZES.len())
        .min_by(|a, b| {
            let away = |i: usize| (f64::from(SIZES[i]) - percent).abs();
            away(*a).total_cmp(&away(*b))
        })
        .unwrap_or(2)
}

/// A group under its title (none: the first).
fn group(
    b: &mut Builder,
    frame: &Frame,
    title: Option<&str>,
    name: &str,
    rows: Vec<SettingRow>,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[3])),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), column);
    if let Some(title) = title {
        let title = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(column, title.node());
        b.still(title);
    }
    let group = SettingGroup::new(&cx, b.tree(), tr(name), rows)?;
    b.tree().append(column, group.node());
    b.live(group);
    Ok(())
}

/// A choice between a few, one pill each.
pub(super) fn segmented(
    b: &mut Builder,
    name: &str,
    all: &[(&'static str, &'static str)],
    now: &str,
) -> Result<Segmented> {
    let cx = Rc::clone(b.cx());
    let names: Vec<&str> = all.iter().map(|(_, n)| tr(n)).collect();
    let at = all.iter().position(|(v, _)| *v == now).unwrap_or(0);
    Segmented::new(&cx, b.tree(), tr(name), &names, at)
}

/// What the material's row says when Windows lets no glass through: a
/// glass chosen then shows its tint only.
fn no_glass(ui: &Ui, chosen: Glass) -> Option<Note> {
    if chosen == Glass::Solid || ui.glass().is_ok_and(|g| g.state() == GlassState::Glass) {
        return None;
    }
    Some(Note {
        level: Level::Info,
        text: tr(
            "Windows shows no glass while its transparency effects are off, energy saver is on or no graphics card is in use.",
        )
        .to_owned(),
    })
}

/// The material's row says whether Windows shows the glass chosen, now;
/// from the first glass on it follows Windows' transparency effects.
fn say_glass() {
    let Some(m) = STATE.with(|s| s.borrow().material.upgrade()) else {
        return;
    };
    let note = no_glass(&m.cx.ui, stored().window_glass);
    if let Some(glass) = m.cx.ui.glass_made() {
        let now = Rc::downgrade(&glass);
        let before = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().followed, now.clone()));
        if !before.ptr_eq(&now) {
            glass.watch(say_glass);
        }
    }
    if m.row.note() == note {
        return;
    }
    let row = m.row.clone();
    m.cx.change_tree(move |tree| {
        if let Err(e) = row.set_note(tree, note, false) {
            crate::log::error("general", &e);
        }
    });
}

/// Builds the two groups into the General page.
pub fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let s = stored();
    let mut controls: Vec<Vec<NodeId>> = Vec::new();
    let mut spots: Vec<(&str, NodeId, NodeId)> = Vec::new();
    let back = at_keyboard();

    let row = |b: &mut Builder, name: &'static str, caption: &'static str, end: Trailing| {
        SettingRow::new(&cx, b.tree(), None, tr(name), Some(tr(caption)), end)
            .map(|r| r.wrap(b.tree()))
    };

    let names = [tr("Automatic"), LANGUAGE_NAMES[0], LANGUAGE_NAMES[1]];
    let at = LANGUAGES.iter().position(|l| *l == s.language).unwrap_or(0);
    let language = Segmented::new(&cx, b.tree(), tr("Language"), &names, at)?;
    language.on_change(|i| {
        let choice = LANGUAGES[i.min(LANGUAGES.len() - 1)];
        later(move || {
            if let Some(app) = super::App::running() {
                if let Err(e) = app.set_language(choice) {
                    super::toasts::unsaved("general", &e);
                }
            }
        });
    });
    let line = row(
        b,
        "Language",
        "Automatic follows Windows' language.",
        Trailing::Control(language.node()),
    )?;
    controls.push(language.items());
    spots.push(("Language", line.node(), language.node()));
    let (starts, switch) = super::starts::row(b)?;
    controls.push(vec![switch]);
    spots.push((super::starts::NAME, starts.node(), switch));
    group(b, frame, None, "General", vec![line, starts])?;
    b.live(language);

    let mut rows = Vec::new();

    let theme = segmented(b, "Mode", &MODES, &s.appearance)?;
    theme.on_change(|i| {
        let choice = MODES[i.min(MODES.len() - 1)].0;
        later(move || appearance::set_theme(choice));
    });
    let line = row(
        b,
        "Mode",
        "For VANTA's own windows. Automatic follows Windows' light or dark mode, as the VANTA bar always does.",
        Trailing::Control(theme.node()),
    )?;
    controls.push(theme.items());
    spots.push(("Mode", line.node(), theme.node()));
    rows.push(line);

    // The accents, and the user's own when it is none of them.
    let mut colours: Vec<(Color, &str)> = ACCENT_PRESETS
        .iter()
        .copied()
        .zip(ACCENTS.map(tr))
        .collect();
    let others = s.accent.filter(|_| swatch_of(s.accent).is_none());
    if let Some(c) = others {
        colours.push((bar_parts::colour(c, 1.0), tr("Your colour")));
    }
    let picked = swatch_of(s.accent).or(others.map(|_| ACCENT_PRESETS.len()));
    let end = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
        Props::default(),
    );
    let chosen = picked.filter(|_| !s.accent_from_wallpaper);
    let swatches = ColorSwatchRow::new(&cx, b.tree(), tr("Accent colour"), &colours, chosen)?;
    swatches.set_enabled(!s.accent_from_wallpaper)?;
    swatches.on_change(move |i| {
        let accent = accent_of(i).or(others.filter(|_| i == ACCENT_PRESETS.len()));
        later(move || appearance::set_accent(accent));
    });
    let own = Button::new(&cx, b.tree(), tr("Custom…"), Variant::Secondary)?
        .describe(tr("Choose any colour as the accent."));
    own.set_enabled(!s.accent_from_wallpaper)?;
    b.tree().append(end, swatches.node());
    b.tree().append(end, own.node());
    let line = row(
        b,
        "Accent colour",
        "For switches, sliders and buttons.",
        Trailing::Control(end),
    )?;
    controls.push(swatches.swatches());
    controls.push(vec![own.node()]);
    spots.push(("Accent colour", line.node(), swatches.node()));
    rows.push(line);

    let wallpaper = Toggle::new(&cx, b.tree(), "")?.on(s.accent_from_wallpaper);
    wallpaper.on_change({
        let (swatches, own) = (swatches.clone(), own.clone());
        move |on| {
            let now = swatches
                .set_enabled(!on)
                .and_then(|()| swatches.select(picked.filter(|_| !on)))
                .and_then(|()| own.set_enabled(!on));
            if let Err(e) = now {
                crate::log::error("general", &e);
            }
            later(move || appearance::set_from_wallpaper(on));
        }
    });
    let node = wallpaper.node();
    let line = row(
        b,
        "Accent from the wallpaper",
        "The main colour of your wallpaper; it changes when the wallpaper does.",
        Trailing::Toggle(wallpaper),
    )?;
    controls.push(vec![node]);
    spots.push(("Accent from the wallpaper", line.node(), node));
    rows.push(line);

    let names: Vec<String> = GLASSES.iter().map(|(_, n)| tr(n).to_owned()).collect();
    let at = GLASSES.iter().position(|(g, _)| *g == s.window_glass);
    let glass = Select::new(&cx, &layer, b.tree(), tr("Window material"), &names, at)?;
    let line = row(
        b,
        "Window material",
        "Solid, or a glass that shows what is behind this window.",
        Trailing::Control(glass.node()),
    )?
    .noted(b.tree(), None)?;
    line.set_note(b.tree(), no_glass(&cx.ui, s.window_glass), false)?;
    let material = Rc::new(Material {
        cx: Rc::clone(&cx),
        row: line.clone(),
    });
    STATE.with(|st| st.borrow_mut().material = Rc::downgrade(&material));
    b.keep(material);
    say_glass();
    glass.on_change(|i| {
        appearance::set_background(GLASSES.get(i).map_or(Glass::Solid, |(g, _)| *g));
        say_glass();
    });
    spots.push(("Window material", line.node(), glass.node()));
    rows.push(line);

    let names: Vec<String> = SIZES.iter().map(|p| trf("{}%", &[p])).collect();
    let at = Some(size_at(s.interface_scale));
    let size = Select::new(&cx, &layer, b.tree(), tr("Interface size"), &names, at)?;
    size.on_change(|i| {
        let percent = SIZES.get(i).copied().unwrap_or(100);
        later(move || appearance::set_scale(f64::from(percent) / 100.0));
    });
    let line = row(
        b,
        "Interface size",
        "How large VANTA's windows are. The overlay keeps its own size.",
        Trailing::Control(size.node()),
    )?;
    spots.push(("Interface size", line.node(), size.node()));
    rows.push(line);

    let fonts = Fonts::read(&cx.text);
    let at = fonts.index(&font_of(&s.ui_font, cx.text.fonts()));
    let font = Select::new(&cx, &layer, b.tree(), tr("Font"), &fonts.names(), at)?;
    font.on_change(move |i| {
        let font = font_stored(fonts.font(i));
        later(move || typography(|s| s.ui_font = font));
    });
    let line = row(
        b,
        "Font",
        "For all the text in VANTA's windows.",
        Trailing::Control(font.node()),
    )?;
    controls.push(vec![font.node()]);
    spots.push(("Font", line.node(), font.node()));
    rows.push(line);

    let digits = segmented(b, "Digits", &DIGITS, &s.digits)?;
    digits.on_change(|i| {
        let digits = DIGITS[i.min(DIGITS.len() - 1)].0;
        later(move || {
            typography(|s| s.digits = digits.to_owned());
        });
    });
    let line = row(
        b,
        "Digits",
        "In Arabic text: 123 or ١٢٣.",
        Trailing::Control(digits.node()),
    )?;
    controls.push(digits.items());
    spots.push(("Digits", line.node(), digits.node()));
    rows.push(line);

    let motion = segmented(b, "Motion", &MOTIONS, &s.motion)?;
    motion.on_change(|i| appearance::set_motion(MOTIONS[i.min(MOTIONS.len() - 1)].0));
    let line = row(
        b,
        "Motion",
        "How the bar, the island and VANTA's windows open, close and move. Off: short fades.",
        Trailing::Control(motion.node()),
    )?;
    controls.push(motion.items());
    spots.push(("Motion", line.node(), motion.node()));
    rows.push(line);

    group(b, frame, Some("Appearance"), "Appearance", rows)?;
    b.live(theme);
    b.live(swatches);
    b.live(own.clone());
    b.live(glass);
    b.live(size);
    b.live(font);
    b.live(digits);
    b.live(motion);
    own_colour(b, &own, s.accent)?;

    for (name, row, control) in spots {
        index.add(
            name,
            arabic(name),
            ("General", arabic("General")),
            Spot {
                page,
                row,
                scroll: Some(frame.scroll().clone()),
                control: Some(control),
            },
        );
    }
    STATE.with(|st| {
        let mut st = st.borrow_mut();
        st.ui = Rc::downgrade(&cx.ui);
        st.controls = controls;
        st.back = back;
    });
    Ok(())
}

/// The font or the digits, changed.
fn typography(change: impl FnOnce(&mut Settings)) {
    let mut s = stored();
    change(&mut s);
    if let Some(app) = super::App::running() {
        if let Err(e) = app.set_typography(&s.ui_font, &s.digits) {
            super::toasts::unsaved("general", &e);
        }
    }
}

/// "Custom…" asks for a colour in a dialog.
fn own_colour(b: &mut Builder, own: &Button, now: Option<Rgb>) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let picker = ColorPicker::new(
        &cx,
        b.tree(),
        &PickerWords {
            name: tr("Colour picker"),
            square: tr("Saturation and brightness"),
            hue: tr("Hue"),
            hex: tr("Hex value"),
            hex_hint: tr("#RRGGBB"),
            eyedropper: tr("Pick a colour from the screen"),
            not_a_colour: tr("Write the colour as six hex digits, for example #7C6CFF."),
        },
        now.map_or(ACCENT_DEFAULT, |c| bar_parts::colour(c, 1.0)),
    )?
    .square_value(|s, v| {
        trf(
            "Saturation {} %, brightness {} %",
            &[&(s * 100.0).round(), &(v * 100.0).round()],
        )
    })
    .hue_value(|h| trf("{} degrees", &[&h.round()]))
    .wide(b.tree(), PICKER);
    let dialog = Dialog::new(
        &cx,
        &layer,
        b.tree(),
        tr("Accent colour"),
        tr("Text on it turns black or white, whichever reads better."),
        &[
            (tr("Cancel"), Variant::Secondary),
            (tr("Use this colour"), Variant::Primary),
        ],
    )?
    .holding(b.tree(), picker.node());
    dialog.on_pick({
        let picker = picker.clone();
        move |i| {
            if i == USE {
                let colour = rgb(picker.colour());
                later(move || appearance::set_accent(Some(colour)));
            }
        }
    });
    let asks = dialog.clone();
    own.on_invoke(move || {
        let window = STATE.with(|s| s.borrow().window.as_ref().and_then(WeakWindow::upgrade));
        if let Some(w) = window {
            if let Err(e) = asks.open(&w, w.focus_shown()) {
                crate::log::error("general", &e);
            }
        }
    });
    b.live(picker);
    b.floating(dialog);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_font_is_offered_by_its_name() {
        let fonts = vanta_ui::text::Fonts::new().unwrap();
        assert_eq!(font_of("", &fonts), Font::Bundled);
        // 0.1.0 kept a file's name.
        let segoe = Font::Installed("Segoe UI".into());
        assert_eq!(font_of("segoeui", &fonts), segoe);
        assert_eq!(font_of("No Such Family 3.3", &fonts), Font::Bundled);
        for f in [Font::Bundled, segoe] {
            assert_eq!(font_of(&font_stored(f.clone()), &fonts), f);
        }
    }

    #[test]
    fn a_saved_size_is_the_nearest_offered() {
        assert_eq!(SIZES[size_at(1.0)], 100);
        assert_eq!(SIZES[size_at(1.3)], 125);
        assert_eq!(SIZES[size_at(0.2)], 85);
        assert_eq!(SIZES[size_at(f64::NAN)], 100);
        for percent in SIZES {
            assert_eq!(SIZES[size_at(f64::from(percent) / 100.0)], percent);
        }
    }

    #[test]
    fn each_swatch_is_its_accent_and_violet_is_none() {
        assert_eq!(rgb(ACCENT_PRESETS[0]), rgb(ACCENT_DEFAULT));
        for i in 0..ACCENT_PRESETS.len() {
            assert_eq!(swatch_of(accent_of(i)), Some(i));
        }
        assert_eq!(accent_of(0), None);
        assert_eq!(swatch_of(Some([1, 2, 3])), None);
    }
}
