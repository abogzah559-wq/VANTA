//! The Aesthetics page's look of the bar (`04` S1.8): every part by
//! itself, in three groups (what the bar is laid on, its apps, its
//! size and place), over the page's preview ([`super::bar_preview`]).
//! A change is saved at once and the bars restyle in the same callback
//! ([`super::bar::relook`]); the height, the corners and the margins, which
//! build the bars again, are saved when the slider settles, the preview
//! following them while they move. The parts, their names and 0.1.0's
//! colours are 0.1.0's taskbar look's (`_dev/research/S1.8-look.md`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_core::bar_look::{
    range, Back, BarLook, Glass, Hide, Labels, Mark, MarkSide, Minimise, Plate, Rgb,
};
use vanta_ui::layout::{Align, Kind, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::colour::ColorSwatchRow;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{Range, Widget};
use windows::core::Result;

use super::bar_layout::Layout;
use super::bar_parts;
use super::bar_preview::Preview;
use super::options::Index;
use super::page::Frame;
use super::settings::Spot;
use crate::i18n::{arabic, tr};

/// What a bar is laid on, as the select lists it.
const BACKS: [(Back, &str); 9] = [
    (Back::None, "None"),
    (Back::Glass(Glass::Solid), "Solid"),
    (Back::Glass(Glass::Clear), "Clear"),
    (Back::Glass(Glass::Frosted), "Frosted"),
    (Back::Glass(Glass::Liquid), "Liquid"),
    (Back::Glass(Glass::Satin), "Satin"),
    (Back::Glass(Glass::Smoked), "Smoked"),
    (Back::Colour, "Colour"),
    (Back::Gradient, "Gradient"),
];

pub(super) const GLASSES: [(Glass, &str); 6] = [
    (Glass::Solid, "Solid"),
    (Glass::Clear, "Clear"),
    (Glass::Frosted, "Frosted"),
    (Glass::Liquid, "Liquid"),
    (Glass::Satin, "Satin"),
    (Glass::Smoked, "Smoked"),
];

const PLATES: [(Plate, &str); 5] = [
    (Plate::Windows, "Windows"),
    (Plate::None, "None"),
    (Plate::Square, "Square"),
    (Plate::Pill, "Pill"),
    (Plate::Outline, "Outline"),
];

const MARKS: [(Mark, &str); 5] = [
    (Mark::Line, "Line"),
    (Mark::Dot, "Dot"),
    (Mark::Pill, "Pill"),
    (Mark::Glow, "Glow"),
    (Mark::Hidden, "Hidden"),
];

const SIDES: [(MarkSide, &str); 2] = [
    (MarkSide::Edge, "By the screen's edge"),
    (MarkSide::Inner, "Away from it"),
];

const LABELS: [(Labels, &str); 3] = [
    (Labels::Never, "Never"),
    (Labels::Active, "The app in front"),
    (Labels::Always, "Always"),
];

const MINIMISES: [(Minimise, &str); 2] =
    [(Minimise::Windows, "Windows"), (Minimise::Genie, "Genie")];

const HIDES: [(Hide, &str); 3] = [
    (Hide::Never, "Never"),
    (Hide::Always, "Always"),
    (Hide::Smart, "Smart"),
];

/// 0.1.0's colours for a mark, a plate and a tint.
pub(super) const COLOURS: [(Rgb, &str); 7] = [
    ([255, 255, 255], "White"),
    ([96, 205, 255], "Blue"),
    ([124, 108, 255], "Violet"),
    ([108, 229, 168], "Green"),
    ([255, 178, 89], "Orange"),
    ([255, 122, 168], "Pink"),
    ([255, 217, 102], "Gold"),
];

/// A coloured bar's colours: 0.1.0's two defaults and black first.
const BAR_COLOURS: [(Rgb, &str); 3] = [
    ([16, 16, 20], "Graphite"),
    ([44, 38, 84], "Indigo"),
    ([0, 0, 0], "Black"),
];

const CAPTION_BACK: &str = "What the bar is laid on. A theme on the bar covers it.";
const CAPTION_STRENGTH: &str =
    "How strong the glass is, or how much of the colour shows. At 0, Clear shows the wallpaper as it is.";
const CAPTION_DARKEN: &str = "Keeps words readable over a bright desktop.";
const CAPTION_SHAPE: &str = "What lies behind each app.";
const CAPTION_MARK: &str = "The mark of an app with windows open.";
const CAPTION_HIGHLIGHT: &str = "A plate behind the app whose window is in front.";
const CAPTION_ICON: &str = "At most the bar's height less 8: make the bar higher for larger ones.";
const CAPTION_LABELS: &str = "Each app's name beside its icon.";
const CAPTION_MAGNIFY: &str = "The app under the pointer grows, its neighbours making room.";
const CAPTION_MAGNIFY_BY: &str = "100 % is its own size. It grows to the bar's height at most: a higher bar or smaller icons leave more room.";
const CAPTION_REACH: &str = "On each side of the app under the pointer.";
const CAPTION_MINIMISE: &str = "Windows: it shrinks toward its app, while Windows animates windows. Genie: it pours into its app, while VANTA's motion is on (General).";
const CAPTION_BOUNCE: &str = "An app hops while it opens and when it asks for attention, while VANTA's motion is on (General).";
const CAPTION_FLOATING_ONLY: &str = "While the bar floats.";
const CAPTION_ROUND: &str = "While the bar floats, or with Centred or Split.";
const CAPTION_LINE: &str = "On a bar as wide as the screen. Not with None or Clear.";
const CAPTION_HIDE: &str = "Smart hides it only while a window reaches under it.";
// What a row needs to be live, said under it as for the floating bar's.
const CAPTION_COLOURED: &str = "With Colour or Gradient.";
const CAPTION_GRADIENT: &str = "With Gradient.";
const CAPTION_GLASS: &str = "Not with Solid, Colour or Gradient.";
const CAPTION_OUTLINE: &str = "A thin light line round each part of the bar.";
const CAPTION_FILLED: &str = "With Square or Pill.";
const CAPTION_OPACITY: &str =
    "How much of the plate shows, with Square or Pill. Clear starts at 0.";
const CAPTION_CORNERED: &str = "With Square or Outline.";
const CAPTION_DRESSED: &str = "With Square, Pill or Outline.";
const CAPTION_MARKED: &str = "While a mark shows.";

/// The look's controls, set again from the look after each change.
struct Controls {
    /// The window's theme: the materials' own strengths differ by it.
    colours: vanta_ui::tokens::Theme,
    back: Select,
    strength: Slider,
    dim: Slider,
    colour: ColorSwatchRow,
    colour2: ColorSwatchRow,
    tint: ColorSwatchRow,
    line: Toggle,
    outline: Toggle,
    plate: Select,
    glass: Select,
    radius: Slider,
    border: Slider,
    plate_line: Slider,
    opacity: Slider,
    plate_colour: ColorSwatchRow,
    mark: Select,
    side: Segmented,
    mark_colour: ColorSwatchRow,
    highlight: Toggle,
    icon: Slider,
    gap: Slider,
    labels: Segmented,
    magnify: Toggle,
    magnify_by: Slider,
    magnify_reach: Slider,
    minimise: Select,
    bounce: Toggle,
    height: Slider,
    corner: Slider,
    margin: Slider,
    hide: Segmented,
}

/// The look and the layout the page shows, and what shows them.
struct Shown {
    controls: Controls,
    preview: Preview,
}

thread_local! {
    /// The page's controls and preview while it shows (its view keeps
    /// them).
    static SHOWN: RefCell<Weak<Shown>> = RefCell::default();
}

pub(super) fn index_of<T: PartialEq + Copy>(all: &[(T, &str)], v: T) -> usize {
    all.iter().position(|(x, _)| *x == v).unwrap_or(0)
}

pub(super) fn names<T>(all: &[(T, &str)]) -> Vec<String> {
    all.iter().map(|(_, n)| tr(n).to_owned()).collect()
}

/// A theme covers the bar: its background is the theme's, not the look's.
fn themed() -> bool {
    vanta_core::paths::data_dir().is_some_and(|dir| {
        let t = vanta_core::settings::load_settings(&dir).themes;
        t.on_bar && t.current.is_some()
    })
}

/// How strong `look`'s background is, where it can be more or less: its
/// own choice, else the glass's (`own`). None for Solid, which has no
/// more or less.
fn strength_of(look: &BarLook, own: impl Fn(Glass) -> Option<u8>) -> Option<u8> {
    match (look.back, look.back_strength) {
        (Back::None | Back::Glass(Glass::Solid), _) => None,
        (_, Some(s)) => Some(s),
        (Back::Glass(g), None) => own(g),
        (_, None) => Some(100),
    }
}

fn layout() -> Layout {
    vanta_core::paths::data_dir().map_or_else(Layout::default, |dir| {
        Layout::from_settings(&vanta_core::settings::load_settings(&dir))
    })
}

/// Saves a change of the look; the bars, the controls and the preview
/// follow.
fn save(change: impl FnOnce(&mut BarLook)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s.bar_look);
    s.bar_look = s.bar_look.clamped();
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("aesthetics", &e);
    }
    super::bar::relook();
    shown_again();
    super::aesthetics_kits::chosen_again();
}

/// The page shows the saved look and layout again.
pub fn shown_again() {
    let Some(shown) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    let look = bar_parts::saved();
    let layout = layout();
    let done = shown
        .controls
        .show(&look, &layout)
        .and_then(|()| shown.preview.show(look, layout));
    if let Err(e) = done {
        crate::log::error("aesthetics", &e);
    }
}

/// The look the page's preview shows, while the page is built (tests).
pub fn preview_look() -> Option<BarLook> {
    preview().map(|p| p.look())
}

/// The page's preview, while the page is built (tests).
pub fn preview() -> Option<Preview> {
    SHOWN.with(|s| s.borrow().upgrade().map(|s| s.preview.clone()))
}

/// The preview follows `change` to the saved look, not saved yet.
fn preview_only(change: impl FnOnce(&mut BarLook)) {
    let Some(shown) = SHOWN.with(|s| s.borrow().upgrade()) else {
        return;
    };
    let mut look = bar_parts::saved();
    change(&mut look);
    if let Err(e) = shown.preview.show(look, layout()) {
        crate::log::error("aesthetics", &e);
    }
}

/// The preview draws its bar again: run within a clock's or a weather's
/// `as_if`, it shows that one, not saved yet.
pub(super) fn preview_again() {
    preview_only(|_| {});
}

/// A colour row of `all`, the first standing for none when `none` names it.
pub(super) fn swatches(
    b: &mut Builder,
    name: &str,
    all: &[(Rgb, &str)],
    first: Option<(vanta_ui::tokens::Color, &str)>,
) -> Result<ColorSwatchRow> {
    let cx = Rc::clone(b.cx());
    let mut colours: Vec<(vanta_ui::tokens::Color, &str)> = Vec::new();
    if let Some(f) = first {
        colours.push((f.0, tr(f.1)));
    }
    colours.extend(
        all.iter()
            .map(|(rgb, n)| (bar_parts::colour(*rgb, 1.0), tr(n))),
    );
    ColorSwatchRow::new(&cx, b.tree(), tr(name), &colours, None)
}

/// Where `value` is in a colour row of `all` that starts with a swatch for
/// none (`with_none`).
pub(super) fn swatch_at(all: &[(Rgb, &str)], value: Option<Rgb>, with_none: bool) -> Option<usize> {
    let off = usize::from(with_none);
    match value {
        None if with_none => Some(0),
        None => None,
        Some(rgb) => all.iter().position(|(c, _)| *c == rgb).map(|i| i + off),
    }
}

/// The colour a row's swatch `i` stands for: none for the first when
/// `with_none`.
pub(super) fn swatch_colour(all: &[(Rgb, &str)], i: usize, with_none: bool) -> Option<Rgb> {
    let i = if with_none { i.checked_sub(1)? } else { i };
    all.get(i).map(|(c, _)| *c)
}

pub(super) fn slider(
    b: &mut Builder,
    name: &str,
    r: &std::ops::RangeInclusive<u8>,
    step: f64,
) -> Result<Slider> {
    let cx = Rc::clone(b.cx());
    Slider::new(
        &cx,
        b.tree(),
        tr(name),
        Range {
            min: f64::from(*r.start()),
            max: f64::from(*r.end()),
            value: f64::from(*r.start()),
            step,
        },
    )
}

pub(super) fn number(v: f64) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

impl Controls {
    /// Every control as `look` and `layout` have it, and live where the
    /// part counts.
    fn show(&self, look: &BarLook, layout: &Layout) -> Result<()> {
        self.back.set_chosen(Some(index_of(&BACKS, look.back)))?;
        // A theme on the bar covers what the bar is laid on.
        let bare = !themed();
        self.back.set_enabled(bare)?;
        let strength = strength_of(look, |g| bar_parts::own_strength(g, self.colours));
        self.strength.set_value(f64::from(strength.unwrap_or(0)))?;
        self.strength.set_enabled(bare && strength.is_some())?;
        self.dim.set_value(f64::from(look.back_dim))?;
        self.dim.set_enabled(bare && look.back != Back::None)?;
        let coloured = bare && matches!(look.back, Back::Colour | Back::Gradient);
        let bar_colours: Vec<(Rgb, &str)> =
            BAR_COLOURS.iter().chain(COLOURS.iter()).copied().collect();
        self.colour
            .select(swatch_at(&bar_colours, Some(look.back_colour), false))?;
        self.colour.set_enabled(coloured)?;
        self.colour2
            .select(swatch_at(&bar_colours, Some(look.back_colour2), false))?;
        self.colour2
            .set_enabled(bare && look.back == Back::Gradient)?;
        let glass = bare && matches!(look.back, Back::Glass(g) if g != Glass::Solid);
        let tints: Vec<(Rgb, &str)> = COLOURS
            .iter()
            .chain(BAR_COLOURS[2..].iter())
            .copied()
            .collect();
        self.tint.select(swatch_at(&tints, look.back_tint, true))?;
        self.tint.set_enabled(glass)?;
        self.line.set_on(look.line)?;
        // What is round has no straight side for it.
        self.line
            .set_enabled(!layout.floating && !layout.islands() && !bar_parts::bare(look))?;
        self.outline.set_on(look.outline)?;
        self.plate.set_chosen(Some(index_of(&PLATES, look.plate)))?;
        let dressed = matches!(look.plate, Plate::Square | Plate::Pill | Plate::Outline);
        let filled = matches!(look.plate, Plate::Square | Plate::Pill);
        self.glass
            .set_chosen(Some(index_of(&GLASSES, look.plate_glass)))?;
        self.glass.set_enabled(filled)?;
        self.radius.set_value(f64::from(look.plate_radius))?;
        self.radius
            .set_enabled(matches!(look.plate, Plate::Square | Plate::Outline))?;
        self.border.set_value(f64::from(look.plate_border))?;
        self.border.set_enabled(dressed)?;
        self.plate_line
            .set_value(f64::from(look.plate_line.unwrap_or(look.plate_opacity)))?;
        self.plate_line
            .set_enabled(dressed && look.plate_border > 0)?;
        self.opacity.set_value(f64::from(look.plate_opacity))?;
        self.opacity.set_enabled(filled)?;
        self.plate_colour.select(swatch_at(
            &COLOURS[1..],
            look.plate_colour.filter(|c| *c != COLOURS[0].0),
            true,
        ))?;
        self.plate_colour.set_enabled(dressed)?;
        self.mark.set_chosen(Some(index_of(&MARKS, look.mark)))?;
        let marked = look.mark != Mark::Hidden;
        self.side.select(index_of(&SIDES, look.mark_side))?;
        for i in 0..SIDES.len() {
            self.side.set_enabled(i, marked)?;
        }
        self.mark_colour
            .select(swatch_at(&COLOURS, look.mark_colour, true))?;
        self.mark_colour.set_enabled(marked)?;
        self.highlight.set_on(look.highlight)?;
        self.icon.set_value(f64::from(look.icon))?;
        self.gap.set_value(f64::from(look.gap))?;
        self.labels.select(index_of(&LABELS, look.labels))?;
        self.magnify.set_on(look.magnify)?;
        self.magnify_by.set_value(f64::from(look.magnify_by))?;
        self.magnify_by.set_enabled(look.magnify)?;
        self.magnify_reach
            .set_value(f64::from(look.magnify_reach))?;
        self.magnify_reach.set_enabled(look.magnify)?;
        self.minimise
            .set_chosen(Some(index_of(&MINIMISES, look.minimise)))?;
        self.bounce.set_on(look.bounce)?;
        self.height.set_value(f64::from(look.height))?;
        let depth = f32::from(look.height);
        self.corner
            .set_value(f64::from(layout.corner(depth).round()))?;
        self.corner
            .set_enabled(layout.floating || layout.islands())?;
        self.margin.set_value(f64::from(layout.inset().round()))?;
        self.margin.set_enabled(layout.floating)?;
        self.hide.select(index_of(&HIDES, look.hide))?;
        Ok(())
    }
}

/// The look's groups, after the Taskbar group, with the page's preview
/// on its `stage`; each row in `index`.
pub fn build(
    b: &mut Builder,
    frame: &Frame,
    stage: &PreviewStage,
    page: usize,
    index: &mut Index<Spot>,
) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let look = bar_parts::saved();
    let preview = Preview::new(&cx, stage, look.clone(), layout())?;

    let back = Select::new(&cx, &layer, b.tree(), tr("Material"), &names(&BACKS), None)?;
    back.on_change(|i| save(|l| l.lay_on(BACKS[i.min(BACKS.len() - 1)].0)));
    let strength = slider(b, "Strength", &range::PERCENT, 5.0)?;
    strength.on_change(|v| preview_only(|l| l.back_strength = Some(number(v))));
    strength.on_settle(|v| save(|l| l.back_strength = Some(number(v))));
    let dim = slider(b, "Darken", &range::PERCENT, 5.0)?;
    dim.on_change(|v| preview_only(|l| l.back_dim = number(v)));
    dim.on_settle(|v| save(|l| l.back_dim = number(v)));
    let bar_colours: Vec<(Rgb, &str)> = BAR_COLOURS.iter().chain(COLOURS.iter()).copied().collect();
    let colour = swatches(b, "Colour", &bar_colours, None)?;
    colour.on_change({
        let all = bar_colours.clone();
        move |i| {
            if let Some(c) = swatch_colour(&all, i, false) {
                save(|l| l.back_colour = c);
            }
        }
    });
    let colour2 = swatches(b, "Second colour", &bar_colours, None)?;
    colour2.on_change({
        let all = bar_colours.clone();
        move |i| {
            if let Some(c) = swatch_colour(&all, i, false) {
                save(|l| l.back_colour2 = c);
            }
        }
    });
    let tints: Vec<(Rgb, &str)> = COLOURS
        .iter()
        .chain(BAR_COLOURS[2..].iter())
        .copied()
        .collect();
    let own = bar_parts::material(&look).fallback(cx.theme);
    let tint = swatches(
        b,
        "Tint",
        &tints,
        Some((own.with_alpha(1.0), "The glass's own")),
    )?;
    tint.on_change({
        let all = tints.clone();
        move |i| save(|l| l.back_tint = swatch_colour(&all, i, true))
    });
    let line = Toggle::new(&cx, b.tree(), "")?.on(look.line);
    line.on_change(|on| save(|l| l.line = on));
    let outline = Toggle::new(&cx, b.tree(), "")?.on(look.outline);
    outline.on_change(|on| save(|l| l.outline = on));

    let plate = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Button shape"),
        &names(&PLATES),
        None,
    )?;
    plate.on_change(|i| save(|l| l.plate = PLATES[i.min(PLATES.len() - 1)].0));
    let glass = Select::new(&cx, &layer, b.tree(), tr("Made of"), &names(&GLASSES), None)?;
    glass.on_change(|i| save(|l| l.make_plates_of(GLASSES[i.min(GLASSES.len() - 1)].0)));
    let radius = slider(b, "Corners", &range::PLATE_RADIUS, 1.0)?;
    radius.on_change(|v| preview_only(|l| l.plate_radius = number(v)));
    radius.on_settle(|v| save(|l| l.plate_radius = number(v)));
    let border = slider(b, "Line round it", &range::BORDER, 1.0)?;
    border.on_change(|v| preview_only(|l| l.plate_border = number(v)));
    border.on_settle(|v| save(|l| l.plate_border = number(v)));
    let plate_line = slider(b, "The line's opacity", &range::PERCENT, 5.0)?;
    plate_line.on_change(|v| preview_only(|l| l.plate_line = Some(number(v))));
    plate_line.on_settle(|v| save(|l| l.plate_line = Some(number(v))));
    let opacity = slider(b, "Opacity", &range::PERCENT, 5.0)?;
    opacity.on_change(|v| preview_only(|l| l.plate_opacity = number(v)));
    opacity.on_settle(|v| save(|l| l.plate_opacity = number(v)));
    let plate_colour = swatches(
        b,
        "Plate colour",
        &COLOURS[1..],
        Some((bar_parts::colour(COLOURS[0].0, 1.0), "White")),
    )?;
    plate_colour.on_change(|i| save(|l| l.plate_colour = swatch_colour(&COLOURS[1..], i, true)));
    let mark = Select::new(&cx, &layer, b.tree(), tr("Mark"), &names(&MARKS), None)?;
    mark.on_change(|i| save(|l| l.mark = MARKS[i.min(MARKS.len() - 1)].0));
    let side_names: Vec<&str> = SIDES.iter().map(|(_, n)| tr(n)).collect();
    let side = Segmented::new(&cx, b.tree(), tr("Mark's side"), &side_names, 0)?;
    side.on_change(|i| save(|l| l.mark_side = SIDES[i.min(SIDES.len() - 1)].0));
    let mark_colour = swatches(
        b,
        "Mark colour",
        &COLOURS,
        Some((cx.accent, "Accent colour")),
    )?;
    mark_colour.on_change(|i| save(|l| l.mark_colour = swatch_colour(&COLOURS, i, true)));
    let highlight = Toggle::new(&cx, b.tree(), "")?.on(look.highlight);
    highlight.on_change(|on| save(|l| l.highlight = on));
    let icon = slider(b, "Icon size", &range::ICON, 1.0)?;
    icon.on_change(|v| preview_only(|l| l.icon = number(v)));
    icon.on_settle(|v| save(|l| l.icon = number(v)));
    let gap = slider(b, "Gap", &range::GAP, 1.0)?;
    gap.on_change(|v| preview_only(|l| l.gap = number(v)));
    gap.on_settle(|v| save(|l| l.gap = number(v)));
    let label_names: Vec<&str> = LABELS.iter().map(|(_, n)| tr(n)).collect();
    let labels = Segmented::new(&cx, b.tree(), tr("Names"), &label_names, 0)?;
    labels.on_change(|i| save(|l| l.labels = LABELS[i.min(LABELS.len() - 1)].0));
    let magnify = Toggle::new(&cx, b.tree(), "")?.on(look.magnify);
    magnify.on_change(|on| save(|l| l.magnify = on));
    let magnify_by = slider(b, "How much it grows (%)", &range::MAGNIFY, 5.0)?;
    magnify_by.on_change(|v| preview_only(|l| l.magnify_by = number(v)));
    magnify_by.on_settle(|v| save(|l| l.magnify_by = number(v)));
    let magnify_reach = slider(b, "Neighbours that grow with it", &range::REACH, 1.0)?;
    magnify_reach.on_change(|v| preview_only(|l| l.magnify_reach = number(v)));
    magnify_reach.on_settle(|v| save(|l| l.magnify_reach = number(v)));
    let minimise = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Minimise windows using"),
        &names(&MINIMISES),
        None,
    )?;
    minimise.on_change(|i| save(|l| l.minimise = MINIMISES[i.min(MINIMISES.len() - 1)].0));
    let bounce = Toggle::new(&cx, b.tree(), "")?.on(look.bounce);
    bounce.on_change(|on| save(|l| l.bounce = on));

    let height = slider(b, "Height", &range::HEIGHT, 2.0)?;
    height.on_change(|v| preview_only(|l| l.height = number(v)));
    height.on_settle(|v| save(|l| l.height = number(v)));
    let corner = slider(b, "Round corners", &range::CORNER, 1.0)?;
    corner.on_change(|v| preview_only(|l| l.corner = Some(number(v))));
    corner.on_settle(|v| {
        save(|l| l.corner = Some(number(v)));
        super::bar::relayout();
    });
    let margin = slider(b, "Distance from the screen's edges", &range::MARGIN, 1.0)?;
    margin.on_change(|v| preview_only(|l| l.margin = Some(number(v))));
    margin.on_settle(|v| {
        save(|l| l.margin = Some(number(v)));
        super::bar::relayout();
    });
    let hide_names: Vec<&str> = HIDES.iter().map(|(_, n)| tr(n)).collect();
    let hide = Segmented::new(&cx, b.tree(), tr("Hide"), &hide_names, 0)?;
    hide.on_change(|i| save(|l| l.hide = HIDES[i.min(HIDES.len() - 1)].0));

    let controls = Controls {
        colours: cx.theme,
        back: back.clone(),
        strength: strength.clone(),
        dim: dim.clone(),
        colour: colour.clone(),
        colour2: colour2.clone(),
        tint: tint.clone(),
        line: line.clone(),
        outline: outline.clone(),
        plate: plate.clone(),
        glass: glass.clone(),
        radius: radius.clone(),
        border: border.clone(),
        plate_line: plate_line.clone(),
        opacity: opacity.clone(),
        plate_colour: plate_colour.clone(),
        mark: mark.clone(),
        side: side.clone(),
        mark_colour: mark_colour.clone(),
        highlight: highlight.clone(),
        icon: icon.clone(),
        gap: gap.clone(),
        labels: labels.clone(),
        magnify: magnify.clone(),
        magnify_by: magnify_by.clone(),
        magnify_reach: magnify_reach.clone(),
        minimise: minimise.clone(),
        bounce: bounce.clone(),
        height: height.clone(),
        corner: corner.clone(),
        margin: margin.clone(),
        hide: hide.clone(),
    };

    type Row<'a> = (&'a str, Option<&'a str>, Trailing);
    let groups: [(&str, Vec<Row>); 3] = [
        (
            "Background",
            vec![
                (
                    "Material",
                    Some(CAPTION_BACK),
                    Trailing::Control(back.node()),
                ),
                (
                    "Strength",
                    Some(CAPTION_STRENGTH),
                    Trailing::Control(strength.node()),
                ),
                (
                    "Darken",
                    Some(CAPTION_DARKEN),
                    Trailing::Control(dim.node()),
                ),
                (
                    "Colour",
                    Some(CAPTION_COLOURED),
                    Trailing::Control(colour.node()),
                ),
                (
                    "Second colour",
                    Some(CAPTION_GRADIENT),
                    Trailing::Control(colour2.node()),
                ),
                ("Tint", Some(CAPTION_GLASS), Trailing::Control(tint.node())),
                (
                    "Line along the edge",
                    Some(CAPTION_LINE),
                    Trailing::Toggle(line.clone()),
                ),
                (
                    "Outline round the bar",
                    Some(CAPTION_OUTLINE),
                    Trailing::Toggle(outline.clone()),
                ),
            ],
        ),
        (
            "App buttons",
            vec![
                (
                    "Button shape",
                    Some(CAPTION_SHAPE),
                    Trailing::Control(plate.node()),
                ),
                (
                    "Made of",
                    Some(CAPTION_FILLED),
                    Trailing::Control(glass.node()),
                ),
                (
                    "Corners",
                    Some(CAPTION_CORNERED),
                    Trailing::Control(radius.node()),
                ),
                (
                    "Line round it",
                    Some(CAPTION_DRESSED),
                    Trailing::Control(border.node()),
                ),
                (
                    "The line's opacity",
                    Some(CAPTION_DRESSED),
                    Trailing::Control(plate_line.node()),
                ),
                (
                    "Opacity",
                    Some(CAPTION_OPACITY),
                    Trailing::Control(opacity.node()),
                ),
                (
                    "Plate colour",
                    Some(CAPTION_DRESSED),
                    Trailing::Control(plate_colour.node()),
                ),
                ("Mark", Some(CAPTION_MARK), Trailing::Control(mark.node())),
                (
                    "Mark's side",
                    Some(CAPTION_MARKED),
                    Trailing::Control(side.node()),
                ),
                (
                    "Mark colour",
                    Some(CAPTION_MARKED),
                    Trailing::Control(mark_colour.node()),
                ),
                (
                    "App in front stands out",
                    Some(CAPTION_HIGHLIGHT),
                    Trailing::Toggle(highlight.clone()),
                ),
                (
                    "Icon size",
                    Some(CAPTION_ICON),
                    Trailing::Control(icon.node()),
                ),
                ("Gap", None, Trailing::Control(gap.node())),
                (
                    "Names",
                    Some(CAPTION_LABELS),
                    Trailing::Control(labels.node()),
                ),
                (
                    "Magnify on hover",
                    Some(CAPTION_MAGNIFY),
                    Trailing::Toggle(magnify.clone()),
                ),
                (
                    "How much it grows (%)",
                    Some(CAPTION_MAGNIFY_BY),
                    Trailing::Control(magnify_by.node()),
                ),
                (
                    "Neighbours that grow with it",
                    Some(CAPTION_REACH),
                    Trailing::Control(magnify_reach.node()),
                ),
                (
                    "Minimise windows using",
                    Some(CAPTION_MINIMISE),
                    Trailing::Control(minimise.node()),
                ),
                (
                    "Bounce",
                    Some(CAPTION_BOUNCE),
                    Trailing::Toggle(bounce.clone()),
                ),
            ],
        ),
        (
            "Size and place",
            vec![
                ("Height", None, Trailing::Control(height.node())),
                (
                    "Round corners",
                    Some(CAPTION_ROUND),
                    Trailing::Control(corner.node()),
                ),
                (
                    "Distance from the screen's edges",
                    Some(CAPTION_FLOATING_ONLY),
                    Trailing::Control(margin.node()),
                ),
                ("Hide", Some(CAPTION_HIDE), Trailing::Control(hide.node())),
            ],
        ),
    ];
    for (title, rows) in groups {
        let mut made = Vec::new();
        for (name, caption, trailing) in rows {
            let control = match &trailing {
                Trailing::Control(n) => *n,
                Trailing::Toggle(t) => t.node(),
                _ => continue,
            };
            let row = SettingRow::new(&cx, b.tree(), None, tr(name), caption.map(tr), trailing)?
                .wrap(b.tree());
            index.add(
                name,
                arabic(name),
                ("Aesthetics", arabic("Aesthetics")),
                Spot {
                    page,
                    row: row.node(),
                    scroll: Some(frame.scroll().clone()),
                    control: Some(control),
                },
            );
            made.push(row);
        }
        // Each group a section under its title, as the Taskbar group is:
        // the title nearer its own group than the one before.
        let column = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[3])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        b.tree().append(frame.groups(), column);
        let heading = Label::new(&cx, b.tree(), tr(title), Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().append(column, heading.node());
        b.still(heading);
        let group = SettingGroup::new(&cx, b.tree(), tr(title), made)?;
        b.tree().append(column, group.node());
        b.live(group);
    }
    b.live(back);
    b.live(strength);
    b.live(dim);
    b.live(colour);
    b.live(colour2);
    b.live(tint);
    b.live(plate);
    b.live(glass);
    b.live(radius);
    b.live(border);
    b.live(plate_line);
    b.live(opacity);
    b.live(plate_colour);
    b.live(mark);
    b.live(side);
    b.live(mark_colour);
    b.live(icon);
    b.live(gap);
    b.live(labels);
    b.live(magnify_by);
    b.live(magnify_reach);
    b.live(minimise);
    b.live(height);
    b.live(corner);
    b.live(margin);
    b.live(hide);
    controls.show(&look, &layout())?;
    let shown = Rc::new(Shown { controls, preview });
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&shown));
    b.keep(shown);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The slider stands where the background is, and is greyed only for
    /// the one that has no more or less.
    #[test]
    fn a_background_says_how_strong_it_is() {
        let of = |back: Back, chosen: Option<u8>| {
            let look = BarLook {
                back,
                back_strength: chosen,
                ..BarLook::default()
            };
            strength_of(&look, |g| (g == Glass::Frosted).then_some(63))
        };
        assert_eq!(of(Back::Glass(Glass::Solid), Some(40)), None);
        assert_eq!(of(Back::None, Some(40)), None);
        assert_eq!(of(Back::Glass(Glass::Frosted), None), Some(63));
        assert_eq!(of(Back::Glass(Glass::Frosted), Some(40)), Some(40));
        assert_eq!(of(Back::Colour, None), Some(100));
        assert_eq!(of(Back::Colour, Some(0)), Some(0));
    }
}
