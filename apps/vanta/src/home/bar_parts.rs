//! The bar's look by parts (`04` S1.8, `vanta_core::bar_look`) as the bars
//! and the Aesthetics page's preview draw it: the sizes it gives
//! ([`Metrics`]), what the bar is laid on ([`material`], [`layers`]). The
//! bars and the preview call the same functions, so the preview cannot
//! differ from the bar.

use std::cell::RefCell;

use vanta_core::bar_look::{Back, BarLook, Glass, Mark, Plate, Rgb};
use vanta_ui::glass::{Backdrop, Kind, Material, Plate as GlassPlate};
use vanta_ui::surface::ui_color;
use vanta_ui::tokens::glass::{Highlight, Knob, FALLBACK_OPACITY, LIQUID};
use vanta_ui::tokens::{contrast, radius, Color, Theme, FILL_SUBTLE, LINE_SUBTLE, TEXT_PRIMARY};
use vanta_ui::ui::Ui;
use vanta_ui::widgets::{muted, neutral, Context, Look};
use windows::core::{Interface, Result};
use windows::UI::Composition::{CompositionBrush, ContainerVisual};
use windows_numerics::Vector2;

thread_local! {
    /// The look the bars show now.
    static CURRENT: RefCell<BarLook> = RefCell::new(BarLook::default());
}

/// The look the bars show now.
pub fn current() -> BarLook {
    CURRENT.with(|c| c.borrow().clone())
}

/// The bars show `look` from now on (they are built or restyled after).
pub fn set_current(look: BarLook) {
    CURRENT.with(|c| *c.borrow_mut() = look.clamped());
}

/// The look saved in the settings.
pub fn saved() -> BarLook {
    vanta_core::paths::data_dir().map_or_else(BarLook::default, |dir| {
        vanta_core::settings::load_settings(&dir).bar_look.clamped()
    })
}

/// Round an app's icon on its plate, as Windows 11's 24-DIP icon on its
/// 40-DIP plate.
const ROUND_ICON: f32 = 16.0;
/// Between a plate and the bar's edges, as Windows 11's 40-DIP plate in
/// its 48-DIP bar.
const ROUND_PLATE: f32 = 8.0;

/// What a look makes of the bar's sizes, DIP.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// How deep the bar is.
    pub depth: f32,
    /// An app's icon, square.
    pub icon: f32,
    /// An app's plate, square: its icon and room round it, within the bar.
    pub plate: f32,
    /// An app's width along the bar: its plate and the gap.
    pub slot: f32,
}

impl Metrics {
    pub fn of(look: &BarLook) -> Self {
        let look = look.clamped();
        let depth = f32::from(look.height);
        let plate = (f32::from(look.icon) + ROUND_ICON).min(depth - ROUND_PLATE);
        Self {
            depth,
            icon: f32::from(look.icon).min(plate),
            plate,
            slot: plate + f32::from(look.gap),
        }
    }

    /// Windows 11's taskbar's.
    pub fn windows() -> Self {
        Self::of(&BarLook::default())
    }
}

/// `rgb` at `alpha` (0–1).
pub fn colour(rgb: Rgb, alpha: f32) -> Color {
    Color {
        r: f32::from(rgb[0]) / 255.0,
        g: f32::from(rgb[1]) / 255.0,
        b: f32::from(rgb[2]) / 255.0,
        a: alpha.clamp(0.0, 1.0),
    }
}

/// The toolkit's material for `glass`.
pub fn kind(glass: Glass) -> Kind {
    match glass {
        Glass::Solid => Kind::Solid,
        Glass::Clear => Kind::Clear,
        Glass::Frosted => Kind::Frosted,
        Glass::Liquid => Kind::Liquid,
        Glass::Satin => Kind::Satin,
        Glass::Smoked => Kind::Smoked,
    }
}

/// The material a glass bar is laid on: the user's strength moves the
/// material's own knob through the range `02` §3 lets the user move it;
/// the tint takes the user's colour. A bar of colours is drawn over no
/// glass ([`layers`]), its plate keeping Frosted's shadow and edge. A bar
/// of nothing shows no more than its outline, when it has one: Liquid's, a
/// light line in a dark one, which is seen on any wallpaper. So does a
/// Clear one: what lies on it is what the user adds, the strength (that
/// much of Windows' blurred picture of what is behind) and the tint.
pub fn material(look: &BarLook) -> Material {
    let glass = match look.back {
        Back::Glass(glass) => glass,
        Back::None => return Material::new(Kind::Liquid),
        Back::Colour | Back::Gradient => return Material::new(Kind::Frosted),
    };
    let mut m = Material::new(kind(glass));
    if let (Some(strength), Some(recipe)) = (look.back_strength, m.kind.recipe()) {
        let k = f32::from(strength.min(100)) / 100.0;
        match recipe.knob {
            Knob::Blur(low, high) => m.overrides.blur = Some(low + k * (high - low)),
            Knob::Tint(low, high) => m.overrides.tint_strength = Some(low + k * (high - low)),
        }
    }
    m.overrides.tint_colour = look.back_tint.map(|t| colour(t, 1.0));
    if glass == Glass::Clear {
        let k = f32::from(look.back_strength.unwrap_or(0).min(100)) / 100.0;
        let tint = match look.back_tint {
            Some(_) => CLEAR_TINT.0 + k * (CLEAR_TINT.1 - CLEAR_TINT.0),
            None => 0.0,
        };
        m.overrides.tint_strength = Some(tint);
        m.overrides.solid = Some(tint.max(k * FALLBACK_OPACITY));
        m.overrides.edge_of = Some(LIQUID.edge);
        m.overrides.highlight = Some(Highlight::None);
    }
    m
}

/// How much of a colour chosen for a Clear bar shows, at no strength and at
/// the whole.
const CLEAR_TINT: (f32, f32) = (0.12, 0.4);

/// Whether the bar paints nothing of its own round what the user adds.
pub fn bare(look: &BarLook) -> bool {
    matches!(look.back, Back::None | Back::Glass(Glass::Clear))
}

/// The mode a bar's content is drawn in: the one whose text reads better
/// on what the look lays the bar on (a glass's colour where nothing shows
/// through it, the colour, the gradient's middle), darkened as the look
/// darkens it; Windows' own mode, `system`, when both read alike. A black
/// or smoked bar in Windows' light mode so keeps light text on it. A bar
/// that lets the wallpaper through is laid on that (`under`, once known).
pub fn theme(look: &BarLook, system: Theme, under: Option<Rgb>) -> Theme {
    // In a contrast theme the plate is the system's, whatever the look is.
    if let Some(s) = vanta_ui::tokens::system() {
        return s.theme();
    }
    let base = match look.back {
        Back::None => match under {
            Some(under) => colour(under, 1.0),
            None => return system,
        },
        Back::Glass(_) => match under {
            Some(under) => colour(under, 1.0),
            None => material(look).fallback(system),
        },
        Back::Colour => colour(look.back_colour, 1.0),
        Back::Gradient => {
            let (a, b) = (
                colour(look.back_colour, 1.0),
                colour(look.back_colour2, 1.0),
            );
            Color {
                r: (a.r + b.r) / 2.0,
                g: (a.g + b.g) / 2.0,
                b: (a.b + b.b) / 2.0,
                a: 1.0,
            }
        }
    };
    let keep = 1.0 - f32::from(dim(look)) / 100.0;
    let laid_on = Color {
        r: base.r * keep,
        g: base.g * keep,
        b: base.b * keep,
        a: 1.0,
    };
    let on_dark = contrast(TEXT_PRIMARY.get(Theme::Dark), laid_on);
    let on_light = contrast(TEXT_PRIMARY.get(Theme::Light), laid_on);
    if on_dark > on_light {
        Theme::Dark
    } else if on_light > on_dark {
        Theme::Light
    } else {
        system
    }
}

/// Where a glass's own knob lies in the range the user may move it, 0–100
/// (`theme`'s tint for a tint knob): what the strength slider shows while
/// the look keeps the material's own.
pub fn own_strength(glass: Glass, theme: Theme) -> Option<u8> {
    let recipe = kind(glass).recipe()?;
    let (value, low, high) = match recipe.knob {
        Knob::Blur(low, high) => (recipe.blur, low, high),
        Knob::Tint(low, high) => (recipe.tint.get(theme).a, low, high),
    };
    let k = if high > low {
        (value - low) / (high - low)
    } else {
        0.0
    };
    Some((k.clamp(0.0, 1.0) * 100.0).round() as u8)
}

/// Whether the bar's own glass shows under its layers.
pub fn glass_shown(look: &BarLook) -> bool {
    matches!(look.back, Back::Glass(_))
}

/// Whether the bar's plate casts its shadow: an island (`island`) has
/// nothing round it, as its window ends where it does.
pub fn shadow_shown(look: &BarLook, island: bool) -> bool {
    !bare(look) && !island
}

/// Whether the hairline along the bar's inner side shows: a bar of nothing
/// (or a Clear one) has it as its outline.
pub fn line_shown(look: &BarLook) -> bool {
    if bare(look) {
        look.outline
    } else {
        look.line
    }
}

/// How much darker the bar is than what it is laid on, in percent: a bar of
/// nothing is not.
fn dim(look: &BarLook) -> u8 {
    if look.back == Back::None {
        0
    } else {
        look.back_dim.min(100)
    }
}

/// What is laid over a bar's glass, in order: its colour or gradient
/// (from the leading end; `rtl` for right to left), then the shade that
/// darkens it.
pub fn layers(ui: &Ui, look: &BarLook, rtl: bool) -> Result<Vec<CompositionBrush>> {
    let c = ui.compositor();
    let strength = f32::from(look.back_strength.unwrap_or(100).min(100)) / 100.0;
    let mut out = Vec::new();
    match look.back {
        Back::None | Back::Glass(_) => {}
        Back::Colour => {
            let brush =
                c.CreateColorBrushWithColor(ui_color(colour(look.back_colour, strength)))?;
            out.push(brush.cast()?);
        }
        Back::Gradient => {
            let brush = c.CreateLinearGradientBrush()?;
            let (from, to) = if rtl { (1.0, 0.0) } else { (0.0, 1.0) };
            brush.SetStartPoint(Vector2 { X: from, Y: 0.5 })?;
            brush.SetEndPoint(Vector2 { X: to, Y: 0.5 })?;
            for (offset, rgb) in [(0.0, look.back_colour), (1.0, look.back_colour2)] {
                let stop = c.CreateColorGradientStopWithOffsetAndColor(
                    offset,
                    ui_color(colour(rgb, strength)),
                )?;
                brush.ColorStops()?.Append(&stop)?;
            }
            out.push(brush.cast()?);
        }
    }
    if dim(look) > 0 {
        let shade = colour([0, 0, 0], f32::from(dim(look)) / 100.0);
        out.push(c.CreateColorBrushWithColor(ui_color(shade))?.cast()?);
    }
    Ok(out)
}

// What lies behind each app, and its mark (`04` S1.8).

/// The line under a running app, and how thick it is.
pub const MARK: (f32, f32) = (6.0, 3.0);
/// The line under the app in front.
pub const MARK_FRONT: f32 = 16.0;
/// The look's other marks (`04` S1.8): Muelle's dot; 0.1.0's dock's pill,
/// longer for the app in front.
pub const DOT: f32 = 4.0;
pub const PILL: (f32, f32) = (5.0, 4.0);
pub const PILL_FRONT: f32 = 14.0;
/// A custom mark's colour on an app not in front, as 0.1.0's dock's.
pub const MARK_BEHIND: f32 = 0.55;
/// A glow's light at its centre: the app in front's, another's.
pub const GLOW: (f32, f32) = (0.5, 0.25);

/// The plate behind the app in front, `corners` round, lighter than the
/// bar as on Windows 11 (`04` S1.6): 6 % white over the dark bar
/// (`line.subtle` as a fill, as a disabled filled control has it;
/// `bg.overlay` is darker than the bar there), a neutral control's plate
/// on the light one.
pub fn raised(cx: &Context, corners: f32) -> Look {
    match cx.theme {
        Theme::Dark => Look::new(
            corners,
            cx.colour(FILL_SUBTLE),
            Some(cx.colour(LINE_SUBTLE)),
        ),
        Theme::Light => neutral(cx, corners, true),
    }
}

/// An app's plate's corners as the look says: Windows 11's `r.sm`, the
/// look's, or half the plate for a pill.
pub fn plate_radius(look: &BarLook, plate: f32) -> f32 {
    match look.plate {
        Plate::Windows | Plate::None => radius::SM,
        Plate::Pill => plate / 2.0,
        Plate::Square | Plate::Outline => f32::from(look.plate_radius),
    }
}

/// Lays into `dress` what lies behind every app as `look` says (`04`
/// S1.8): for a square or a pill, a plate of its glass (its opacity the
/// glass's tint) or of its colour; a line round it `plate_border` wide, as
/// strong as `plate_line` says; for an outline, the line alone. Windows' and none: nothing. Returns
/// the glass plate laid in, to be kept while it shows. `size`: the plate's
/// width (wider with the app's name) and height; `backdrop`: the bar's host
/// backdrop, or the window's own in the preview.
pub fn dress_plate(
    cx: &Context,
    dress: &ContainerVisual,
    look: &BarLook,
    size: (f32, f32),
    backdrop: Backdrop,
) -> Result<Option<GlassPlate>> {
    let (w, plate) = size;
    dress.Children()?.RemoveAll()?;
    let filled = matches!(look.plate, Plate::Square | Plate::Pill);
    let lined = filled || look.plate == Plate::Outline;
    if !lined {
        return Ok(None);
    }
    let mut kept = None;
    let corners = plate_radius(look, plate);
    let alpha = f32::from(look.plate_opacity.min(100)) / 100.0;
    let rgb = look.plate_colour.unwrap_or([255, 255, 255]);
    let c = cx.ui.compositor();
    if filled {
        if look.plate_glass == Glass::Solid {
            let shape = c.CreateShapeVisual()?;
            shape.SetSize(Vector2 { X: w, Y: plate })?;
            let outline = c.CreateRoundedRectangleGeometry()?;
            outline.SetSize(Vector2 { X: w, Y: plate })?;
            outline.SetCornerRadius(Vector2 {
                X: corners,
                Y: corners,
            })?;
            let fill = c.CreateSpriteShapeWithGeometry(&outline)?;
            fill.SetFillBrush(&c.CreateColorBrushWithColor(ui_color(colour(rgb, alpha)))?)?;
            shape.Shapes()?.Append(&fill)?;
            dress.Children()?.InsertAtTop(&shape)?;
        } else {
            let mut material = Material::new(kind(look.plate_glass));
            material.overrides.tint_strength = Some(alpha);
            material.overrides.tint_colour = look.plate_colour.map(|c| colour(c, 1.0));
            material.overrides.edge = Some(0.0);
            if look.plate_glass == Glass::Clear {
                material.overrides.highlight = Some(Highlight::None);
                material.overrides.solid = Some(alpha);
            }
            let glass = GlassPlate::new(&cx.ui, material, backdrop, corners, cx.theme, cx.scale)?;
            glass.show_shadow(false)?;
            glass.set_size(&cx.ui, w, plate)?;
            dress.Children()?.InsertAtTop(glass.visual())?;
            kept = Some(glass);
        }
    }
    let border = f32::from(look.plate_border.min(3));
    if border > 0.0 {
        let shape = c.CreateShapeVisual()?;
        shape.SetSize(Vector2 { X: w, Y: plate })?;
        let outline = c.CreateRoundedRectangleGeometry()?;
        // The line inside the plate's edge.
        outline.SetOffset(Vector2 {
            X: border / 2.0,
            Y: border / 2.0,
        })?;
        outline.SetSize(Vector2 {
            X: w - border,
            Y: plate - border,
        })?;
        let inner = (corners - border / 2.0).max(0.0);
        outline.SetCornerRadius(Vector2 { X: inner, Y: inner })?;
        let line = c.CreateSpriteShapeWithGeometry(&outline)?;
        let strong = f32::from(look.plate_line.unwrap_or(look.plate_opacity).min(100)) / 100.0;
        line.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour(rgb, strong)))?)?;
        line.SetStrokeThickness(border)?;
        shape.Shapes()?.Append(&line)?;
        dress.Children()?.InsertAtTop(&shape)?;
    }
    Ok(kept)
}

/// A mark's size as `look` draws it, for the app in front or another.
pub fn mark_size(look: &BarLook, front: bool) -> (f32, f32) {
    match look.mark {
        Mark::Dot => (DOT, DOT),
        Mark::Pill if front => (PILL_FRONT, PILL.1),
        Mark::Pill => PILL,
        _ if front => (MARK_FRONT, MARK.1),
        _ => MARK,
    }
}

/// A mark's colour: Windows' (the accent in front, muted otherwise) or the
/// look's (fainter behind).
pub fn mark_colour(cx: &Context, look: &BarLook, front: bool) -> Color {
    match look.mark_colour {
        None if front => cx.accent,
        None => muted(cx),
        Some(rgb) => colour(rgb, if front { 1.0 } else { MARK_BEHIND }),
    }
}

/// A glow's light behind a running app: the front app's mark colour (as
/// [`mark_colour`] gives it), fainter behind the others, as strong out to
/// the icon's edge (the icon hides its middle) and fading to nothing at
/// the plate's. Not the others' own: `text.secondary` a quarter strong
/// does not show on a dark bar.
pub fn glow(cx: &Context, look: &BarLook, front: bool) -> Result<CompositionBrush> {
    let colour = mark_colour(cx, look, true);
    let c = cx.ui.compositor();
    let light = c.CreateRadialGradientBrush()?;
    let centre = if front { GLOW.0 } else { GLOW.1 };
    let m = Metrics::of(look);
    let edge = (m.icon / m.plate).clamp(0.0, 1.0);
    for (offset, alpha) in [(0.0, centre), (edge, centre), (1.0, 0.0)] {
        let stop = c.CreateColorGradientStopWithOffsetAndColor(
            offset,
            ui_color(colour.with_alpha(alpha)),
        )?;
        light.ColorStops()?.Append(&stop)?;
    }
    light.cast()
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::bar_look::Glass;

    #[test]
    fn a_contrast_theme_says_the_bars_mode_whatever_its_look_is() {
        use vanta_ui::tokens::{set_system, System, TEXT_PRIMARY};
        let black = BarLook {
            back: Back::Colour,
            back_colour: [0, 0, 0],
            ..BarLook::default()
        };
        assert_eq!(theme(&black, Theme::Light, None), Theme::Dark);
        let (light, dark) = (TEXT_PRIMARY.dark, TEXT_PRIMARY.light);
        for (window, text, mode) in [(light, dark, Theme::Light), (dark, light, Theme::Dark)] {
            set_system(Some(System {
                window,
                text,
                faint: text,
                chosen: text,
            }));
            for look in [&black, &BarLook::default()] {
                assert_eq!(theme(look, Theme::Dark, None), mode);
                assert_eq!(theme(look, Theme::Light, None), mode);
            }
        }
        set_system(None);
    }

    #[test]
    fn an_apps_plate_has_the_corners_chosen() {
        let look = |plate, plate_radius| BarLook {
            plate,
            plate_radius,
            ..BarLook::default()
        };
        for r in [0, 5, 12] {
            assert_eq!(plate_radius(&look(Plate::Square, r), 40.0), f32::from(r));
            assert_eq!(plate_radius(&look(Plate::Outline, r), 40.0), f32::from(r));
            assert_eq!(plate_radius(&look(Plate::Pill, r), 40.0), 20.0);
            assert_eq!(plate_radius(&look(Plate::Windows, r), 40.0), radius::SM);
        }
    }

    #[test]
    fn a_bar_s_content_reads_on_what_it_is_laid_on() {
        let windows = BarLook::default();
        assert_eq!(theme(&windows, Theme::Light, None), Theme::Light);
        assert_eq!(theme(&windows, Theme::Dark, None), Theme::Dark);
        let black = Back::Colour;
        for back in [black, Back::Glass(Glass::Smoked)] {
            let dark = BarLook {
                back,
                back_colour: [0, 0, 0],
                ..BarLook::default()
            };
            assert_eq!(theme(&dark, Theme::Light, None), Theme::Dark, "{back:?}");
            assert_eq!(theme(&dark, Theme::Dark, None), Theme::Dark, "{back:?}");
        }
        let white = BarLook {
            back: Back::Colour,
            back_colour: [255, 255, 255],
            ..BarLook::default()
        };
        assert_eq!(theme(&white, Theme::Dark, None), Theme::Light);
        let dimmed = BarLook {
            back_dim: 100,
            ..BarLook::default()
        };
        assert_eq!(theme(&dimmed, Theme::Light, None), Theme::Dark);
    }

    /// "None" lets everything through: no glass, shadow, shade or line; its
    /// text reads on the wallpaper that shows, in Windows' mode until that
    /// is known. So does Clear's.
    #[test]
    fn a_bar_of_nothing_shows_only_the_outline_asked_for() {
        let mut none = BarLook {
            back: Back::None,
            back_dim: 40,
            ..BarLook::default()
        };
        assert!(!glass_shown(&none) && !shadow_shown(&none, false) && !line_shown(&none));
        assert_eq!(dim(&none), 0);
        none.outline = true;
        assert!(line_shown(&none));
        let clear = BarLook {
            back: Back::Glass(Glass::Clear),
            ..BarLook::default()
        };
        assert!(glass_shown(&clear) && !shadow_shown(&clear, false) && !line_shown(&clear));
        let frosted = BarLook::default();
        assert!(shadow_shown(&frosted, false) && !shadow_shown(&frosted, true));
        assert!(line_shown(&frosted));
        for system in [Theme::Dark, Theme::Light] {
            assert_eq!(theme(&none, system, None), system);
            assert_eq!(theme(&clear, system, None), system);
            for look in [&none, &clear] {
                assert_eq!(theme(look, system, Some([235, 240, 250])), Theme::Light);
                assert_eq!(theme(look, system, Some([14, 30, 26])), Theme::Dark);
            }
        }
    }

    /// Clear's own is nothing: no tint, no light on it, nothing when Windows
    /// shows no glass either. What is added is there, and as much of it.
    #[test]
    fn a_clear_bar_is_made_of_what_is_added_to_it() {
        let of = |strength: Option<u8>, tint: Option<Rgb>| {
            let m = material(&BarLook {
                back: Back::Glass(Glass::Clear),
                back_strength: strength,
                back_tint: tint,
                ..BarLook::default()
            });
            let p = m.params(Theme::Dark).unwrap();
            assert_eq!((p.highlight, p.edge), (Highlight::None, LIQUID.edge));
            (p.blur, p.tint.a, m.fallback(Theme::Dark).a)
        };
        assert_eq!(of(None, None), (0.0, 0.0, 0.0));
        assert_eq!(of(Some(0), None), (0.0, 0.0, 0.0));
        assert_eq!(of(Some(50), None), (3.0, 0.0, 0.46));
        assert_eq!(of(None, Some([255, 0, 0])), (0.0, 0.12, 0.12));
        assert_eq!(of(Some(100), Some([255, 0, 0])), (6.0, 0.4, 0.92));
        assert_eq!(own_strength(Glass::Clear, Theme::Dark), Some(0));
    }

    #[test]
    fn windows_look_gives_windows_11_s_sizes() {
        let m = Metrics::windows();
        assert_eq!((m.depth, m.icon, m.plate, m.slot), (48.0, 24.0, 40.0, 44.0));
    }

    #[test]
    fn a_plate_stays_inside_the_bar_and_an_icon_on_its_plate() {
        let look = BarLook {
            icon: 64,
            height: 36,
            gap: 0,
            ..BarLook::default()
        };
        let m = Metrics::of(&look);
        assert_eq!((m.depth, m.plate, m.icon, m.slot), (36.0, 28.0, 28.0, 28.0));
        let big = Metrics::of(&BarLook {
            icon: 64,
            height: 88,
            gap: 16,
            ..BarLook::default()
        });
        assert_eq!((big.plate, big.icon, big.slot), (80.0, 64.0, 96.0));
    }

    #[test]
    fn strength_moves_the_material_s_own_knob_through_its_range() {
        let frosted = |s| {
            material(&BarLook {
                back: Back::Glass(Glass::Frosted),
                back_strength: s,
                ..BarLook::default()
            })
        };
        // Frosted's knob is its blur, 12–40 (`02` §3).
        assert_eq!(frosted(Some(0)).overrides.blur, Some(12.0));
        assert_eq!(frosted(Some(100)).overrides.blur, Some(40.0));
        assert_eq!(frosted(None).overrides.blur, None);
        // Smoked's is its tint, 30–70 %.
        let smoked = material(&BarLook {
            back: Back::Glass(Glass::Smoked),
            back_strength: Some(50),
            ..BarLook::default()
        });
        assert_eq!(smoked.overrides.tint_strength, Some(0.5));
        // Frosted's own blur, 24, lies at 3/7 of its range.
        assert_eq!(own_strength(Glass::Frosted, Theme::Dark), Some(43));
        assert_eq!(own_strength(Glass::Solid, Theme::Dark), None);
    }
}
