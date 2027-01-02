//! The design tokens of `02-DESIGN-SYSTEM.md`: the only place a colour,
//! radius or spacing value is written (`cargo xtask ui-lint` checks).

use std::cell::Cell;

/// A colour, straight (not premultiplied) alpha, 0–1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    /// From `0xRRGGBB`, opaque.
    pub const fn rgb(hex: u32) -> Self {
        Self {
            r: ((hex >> 16) & 0xFF) as f32 / 255.0,
            g: ((hex >> 8) & 0xFF) as f32 / 255.0,
            b: (hex & 0xFF) as f32 / 255.0,
            a: 1.0,
        }
    }

    /// The same colour at `alpha` (0–1).
    pub const fn with_alpha(self, alpha: f32) -> Self {
        Self { a: alpha, ..self }
    }
}

/// Light or dark: every colour token has one value for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Dark,
    Light,
}

/// A colour token: its dark and light values, and what it is in Windows'
/// high contrast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Token {
    pub dark: Color,
    pub light: Color,
    part: Part,
}

/// Which of Windows' colours a token is while a contrast theme is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// What things lie on.
    Ground,
    /// Text, and the lines that part things: Windows draws both in one
    /// colour.
    Ink,
    /// Text that is off.
    Faint,
    /// None: as in the theme.
    Own,
}

impl Token {
    pub fn get(self, theme: Theme) -> Color {
        let own = match theme {
            Theme::Dark => self.dark,
            Theme::Light => self.light,
        };
        match (system(), self.part) {
            (None, _) | (_, Part::Own) => own,
            (Some(s), Part::Ground) => s.window,
            (Some(s), Part::Ink) => s.text,
            (Some(s), Part::Faint) => s.faint,
        }
    }
}

const fn token(dark: Color, light: Color, part: Part) -> Token {
    Token { dark, light, part }
}

/// Windows' own colours while a contrast theme is on (`02` §11: the
/// system's colours, no glass).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct System {
    /// A window's background.
    pub window: Color,
    /// Text on it.
    pub text: Color,
    /// Text that is off.
    pub faint: Color,
    /// What is chosen.
    pub chosen: Color,
}

impl System {
    /// The theme its window is nearer to.
    pub fn theme(&self) -> Theme {
        if contrast(self.window, WHITE) >= contrast(self.window, BLACK) {
            Theme::Dark
        } else {
            Theme::Light
        }
    }
}

thread_local! {
    static SYSTEM: Cell<Option<System>> = const { Cell::new(None) };
}

/// The system's colours that every token of this thread takes; none while no
/// contrast theme is on.
pub fn system() -> Option<System> {
    SYSTEM.with(Cell::get)
}

/// The tokens of this thread take `colours` from now on (none: their own).
/// Whether that is a change.
pub fn set_system(colours: Option<System>) -> bool {
    SYSTEM.with(|s| s.replace(colours)) != colours
}

pub const WHITE: Color = Color::rgb(0xFFFFFF);
pub(crate) const BLACK: Color = Color::rgb(0x000000);

/// Window background.
pub const BG_BASE: Token = token(Color::rgb(0x0A0A0B), Color::rgb(0xF6F6F7), Part::Ground);
/// Cards, panels.
pub const BG_RAISED: Token = token(Color::rgb(0x111113), WHITE, Part::Ground);
/// Menus, popovers, dialogs.
pub const BG_OVERLAY: Token = token(Color::rgb(0x17171A), WHITE, Part::Ground);
/// Wells, code, preview stages.
pub const BG_INSET: Token = token(Color::rgb(0x070708), Color::rgb(0xEDEDEF), Part::Ground);
/// Card borders.
pub const LINE_SUBTLE: Token = token(WHITE.with_alpha(0.06), BLACK.with_alpha(0.06), Part::Ink);
/// Inputs, separators on hover.
pub const LINE_STRONG: Token = token(WHITE.with_alpha(0.12), BLACK.with_alpha(0.12), Part::Ink);
/// [`LINE_SUBTLE`] as the fill of what carries more on it (the plate of a
/// control that is off): the same colour, and in a contrast theme still a
/// wash, where a line is as strong as the text on it.
pub const FILL_SUBTLE: Token = token(LINE_SUBTLE.dark, LINE_SUBTLE.light, Part::Own);
/// [`LINE_STRONG`] as such a fill (a switch's track, a badge).
pub const FILL_STRONG: Token = token(LINE_STRONG.dark, LINE_STRONG.light, Part::Own);
pub const TEXT_PRIMARY: Token = token(Color::rgb(0xF4F4F5), Color::rgb(0x0B0B0C), Part::Ink);
/// Descriptions.
pub const TEXT_SECONDARY: Token = token(Color::rgb(0xA1A1AA), Color::rgb(0x52525B), Part::Ink);
/// Captions, disabled.
pub const TEXT_TERTIARY: Token = token(Color::rgb(0x6B6B73), Color::rgb(0x8A8A93), Part::Faint);
/// The default accent (the user may choose another).
pub const ACCENT_DEFAULT: Color = Color::rgb(0x7C6CFF);
/// Accents offered beside the user's own colour: the default first, then
/// hues around the circle at about its lightness (text on each takes the
/// same colour as on the default, by the contrast rule above).
pub const ACCENT_PRESETS: [Color; 7] = [
    ACCENT_DEFAULT,
    Color::rgb(0x4C8DFF),
    Color::rgb(0x1FA6BF),
    Color::rgb(0x2E9E62),
    Color::rgb(0xC77F12),
    Color::rgb(0xE0603A),
    Color::rgb(0xD94C86),
];
/// Laid over an element's background while the pointer is over it: 3 %
/// white, and 3 % black in the light theme, where white over white shows
/// nothing (Windows 11 darkens light surfaces under the pointer).
pub const HOVER_LIFT: Token = token(WHITE.with_alpha(0.03), BLACK.with_alpha(0.03), Part::Own);

/// `accent.soft`: the accent at 16 % in dark, 12 % in light (a selected
/// row's fill).
pub const fn accent_soft(accent: Color, theme: Theme) -> Color {
    soft(accent, theme)
}

/// A colour as `accent.soft` has the accent: at 16 % in dark, 12 % in
/// light (the fill of a badge or a banner of a status).
pub const fn soft(c: Color, theme: Theme) -> Color {
    match theme {
        Theme::Dark => c.with_alpha(0.16),
        Theme::Light => c.with_alpha(0.12),
    }
}

/// Status colours (dark values; light ones are 12 % darker: [`status`]).
pub const OK: Color = Color::rgb(0x3DD68C);
pub const WARN: Color = Color::rgb(0xF5B44A);
pub const DANGER: Color = Color::rgb(0xF2555A);
pub const INFO: Color = Color::rgb(0x4DA3FF);

/// A status colour in `theme`: as it is in dark, 12 % darker in light, and
/// the text's in a contrast theme (Windows has none of its own: the words
/// and the sign beside them say what it is).
pub fn status(c: Color, theme: Theme) -> Color {
    if let Some(s) = system() {
        return s.text;
    }
    match theme {
        Theme::Dark => c,
        Theme::Light => Color {
            r: c.r * 0.88,
            g: c.g * 0.88,
            b: c.b * 0.88,
            a: c.a,
        },
    }
}

/// The lift over a filled plate (the accent, danger) under the pointer:
/// 3 % (`02` §5) away from the text on it, so that the text keeps its
/// contrast hovered and pressed. Dark text on it: it lightens, in the light
/// theme too (as Windows 11's accent buttons do).
pub fn lift_on(fill: Color) -> Color {
    if text_on(fill) == WHITE {
        BLACK.with_alpha(0.03)
    } else {
        WHITE.with_alpha(0.03)
    }
}

/// Text on a fill of `fill` (`02` §1, text on the accent): `#FFFFFF` or
/// `#0A0A0B`, whichever stands out from it more.
pub fn text_on(fill: Color) -> Color {
    const DARK: Color = Color::rgb(0x0A0A0B);
    if contrast(WHITE, fill) >= contrast(DARK, fill) {
        WHITE
    } else {
        DARK
    }
}

/// `accent` as `theme` shows it: itself, or, where a switch or a mark in it
/// would not stand out from a card (3:1, WCAG 2's least for a control),
/// lighter in the dark theme and darker in the light one, by the least that
/// does. The user's own accent, or the wallpaper's, may be any colour. In a
/// contrast theme it is Windows' colour of what is chosen.
pub fn accent_seen(accent: Color, theme: Theme) -> Color {
    if let Some(s) = system() {
        return s.chosen;
    }
    let ground = BG_RAISED.get(theme);
    let end = match theme {
        Theme::Dark => WHITE,
        Theme::Light => BLACK,
    };
    let toward = |k: f32| Color {
        r: accent.r + (end.r - accent.r) * k,
        g: accent.g + (end.g - accent.g) * k,
        b: accent.b + (end.b - accent.b) * k,
        a: accent.a,
    };
    (0..=100)
        .map(|n| toward(n as f32 / 100.0))
        .find(|&c| contrast(c, ground) >= 3.0)
        .unwrap_or(end)
}

/// The contrast ratio of two opaque colours as WCAG 2 has it: from 1 (the
/// same) to 21 (black and white).
pub fn contrast(a: Color, b: Color) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `c`, a dark theme's status colour or one the user chose, as it is drawn
/// over a theme's picture (`04` S6): made lighter with white until it is as
/// light as the secondary text. A picture is darkened for the dimmest of
/// what is drawn on it: one deep red would take it nearly to black.
pub fn over_theme(c: Color) -> Color {
    let enough = luminance(TEXT_SECONDARY.get(Theme::Dark));
    let with = |t: f32| {
        let v = |v: f32| v + (1.0 - v) * t;
        Color {
            r: v(c.r),
            g: v(c.g),
            b: v(c.b),
            a: c.a,
        }
    };
    (0..50)
        .map(|i| with(i as f32 / 50.0))
        .find(|c| luminance(*c) >= enough)
        .unwrap_or_else(|| with(1.0))
}

/// An opaque colour's relative luminance (WCAG 2).
fn luminance(c: Color) -> f32 {
    let linear = |v: f32| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
}

/// Radii, DIP (`r.full` is half the element's height).
pub mod radius {
    /// Chips, key caps.
    pub const XS: f32 = 6.0;
    /// What Windows 11 gives a program's window, where VANTA draws one.
    pub const WINDOW: f32 = 8.0;
    /// Buttons, inputs.
    pub const SM: f32 = 10.0;
    /// Rows, small cards.
    pub const MD: f32 = 14.0;
    /// Cards, dialogs.
    pub const LG: f32 = 20.0;
    /// Hero stages, island.
    pub const XL: f32 = 28.0;
}

/// The focus ring: this many physical pixels of `accent`, this many
/// pixels out from the element.
pub mod focus {
    pub const RING_PX: f32 = 2.0;
    pub const GAP_PX: f32 = 2.0;
}

/// Spacing, DIP.
pub mod space {
    /// The scale; every gap and padding is one of these.
    pub const SCALE: [f32; 10] = [2.0, 4.0, 8.0, 12.0, 16.0, 20.0, 24.0, 32.0, 40.0, 56.0];
    pub const PAGE_GUTTER: f32 = 32.0;
    pub const CARD_PADDING: f32 = 20.0;
    pub const CARD_GAP: f32 = 16.0;
    /// A border is one physical pixel wide.
    pub const BORDER_PX: f32 = 1.0;
}

/// The type scale (`02` §2), DIP. Weights are the same for Latin and
/// Arabic: 400 Regular, 500 Medium, 600 SemiBold.
pub mod typography {
    /// One step of the scale.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Step {
        pub size: f32,
        pub line: f32,
        pub weight: u16,
        /// Letter spacing as a fraction of the size, for Latin only.
        pub tracking: f32,
    }

    /// Page title.
    pub const DISPLAY: Step = Step {
        size: 28.0,
        line: 34.0,
        weight: 600,
        tracking: 0.0,
    };
    /// Section title, dialog title.
    pub const TITLE: Step = Step {
        size: 18.0,
        line: 24.0,
        weight: 600,
        tracking: 0.0,
    };
    /// The default.
    pub const BODY: Step = Step {
        size: 14.0,
        line: 20.0,
        weight: 400,
        tracking: 0.0,
    };
    /// Row labels, buttons.
    pub const BODY_STRONG: Step = Step {
        size: 14.0,
        line: 20.0,
        weight: 500,
        tracking: 0.0,
    };
    /// Descriptions under labels.
    pub const CAPTION: Step = Step {
        size: 12.0,
        line: 16.0,
        weight: 400,
        tracking: 0.0,
    };
    /// Badges, key caps, overlines.
    pub const MICRO: Step = Step {
        size: 11.0,
        line: 14.0,
        weight: 500,
        tracking: 0.04,
    };
    /// An Arabic line is the step's line height times this.
    pub const ARABIC_LINE: f32 = 1.1;
}

/// Icons (`02` §6): Lucide, drawn in a box this many DIPs square with a
/// stroke this many DIPs wide, whatever the box.
pub mod icon {
    pub const BOX: f32 = 20.0;
    pub const STROKE: f32 = 1.5;
}

/// Motion (`02` §5): every movement is a spring; nothing lasts longer than
/// 420 ms.
pub mod motion {
    /// A spring: its damping ratio (1 = critically damped, below 1 it
    /// overshoots) and the period of its undamped oscillation (2π / ω), in
    /// seconds.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Spring {
        pub damping: f32,
        pub period: f32,
    }

    /// Toggles, checkmarks, press feedback.
    pub const SNAP: Spring = Spring {
        damping: 1.0,
        period: 0.120,
    };
    /// Position and size changes, a selection indicator travelling.
    pub const MOVE: Spring = Spring {
        damping: 0.86,
        period: 0.260,
    };
    /// Menus, popovers, toasts, the island expanding.
    pub const POP: Spring = Spring {
        damping: 0.72,
        period: 0.320,
    };
    /// Page transitions, large reflow.
    pub const GENTLE: Spring = Spring {
        damping: 1.0,
        period: 0.420,
    };

    /// With Windows' animation effects off, all motion becomes an opacity
    /// fade this long, in seconds.
    pub const REDUCED_FADE: f32 = 0.090;
    /// Entering content travels this far (DIPs) from the direction of
    /// travel.
    pub const ENTER_DISTANCE: f32 = 8.0;
    /// Leaving lasts this share of entering.
    pub const LEAVE_SHARE: f32 = 0.6;
    /// A page that goes fades out this long, in seconds (`02` §8)...
    pub const PAGE_OUT: f32 = 0.080;
    /// ...and the page that comes rises this far (DIPs), with `m.gentle`.
    pub const PAGE_RISE: f32 = 12.0;
    /// A list's items start this long after each other, in seconds...
    pub const STAGGER: f32 = 0.018;
    /// ...the first this many of them.
    pub const STAGGER_ITEMS: usize = 8;
    /// A pressed element shrinks to this (with `m.snap`).
    pub const PRESS_SCALE: f32 = 0.97;
}

/// Micro-interactions (`02` §5); the values `02` leaves open are chosen in
/// `_dev/decisions.md` (F1.7).
pub mod micro {
    use super::{Color, WHITE};

    /// An icon turns into its pair over this long, seconds.
    pub const MORPH: f32 = 0.180;
    /// A refused action shakes this many cycles this far either way (DIP),
    /// one cycle per `m.snap` period.
    pub const SHAKE_CYCLES: u32 = 3;
    pub const SHAKE_DISTANCE: f32 = 6.0;
    /// A destructive action held down this long (seconds) is confirmed; its
    /// ring is this wide (DIP).
    pub const HOLD: f32 = 0.700;
    pub const HOLD_RING: f32 = 2.0;
    /// The pointer pulls a magnetic control at most this far (DIP).
    pub const MAGNETIC: f32 = 3.0;
    /// The arrow of a primary "go" button steps this far forward while the
    /// pointer is over it (DIP).
    pub const ARROW_STEP: f32 = 4.0;
    /// A recording indicator sends out a ring this often (seconds), which
    /// grows this far from the indicator's edge (DIP) as it fades.
    pub const PULSE_EVERY: f32 = 1.0;
    pub const PULSE_GROWTH: f32 = 8.0;
    /// A spot the user was taken to flashes this many times, one each
    /// `PULSE_EVERY`.
    pub const FLASH_TIMES: i32 = 2;
    /// The light under the pointer on a card, in its middle.
    pub const GLARE: Color = WHITE.with_alpha(0.08);
}

/// The widgets' measures (`02` §4, §7), DIP; the values `02` leaves open
/// are chosen in `_dev/decisions.md` (F1.8).
pub mod widget {
    /// Buttons: the two heights, the padding at their sides, and the gap
    /// between an icon and a label.
    pub const BUTTON_SMALL: f32 = 32.0;
    pub const BUTTON_LARGE: f32 = 40.0;
    pub const BUTTON_PAD_SMALL: f32 = 12.0;
    pub const BUTTON_PAD_LARGE: f32 = 16.0;
    pub const ICON_GAP: f32 = 8.0;
    /// Slide to confirm (`02` §5): its length (a slider's), and how far
    /// its thumb is inset in the track (as tall as a large button).
    pub const SLIDE_WIDTH: f32 = 240.0;
    pub const SLIDE_INSET: f32 = 4.0;
    /// The switch: its track, its knob, and how far the knob stretches
    /// while it travels.
    pub const TOGGLE: (f32, f32) = (44.0, 24.0);
    pub const KNOB: f32 = 16.0;
    pub const KNOB_STRETCH: f32 = 4.0;
    /// A check box's box, a radio button's circle and its dot, and the gap
    /// between one of them (or a switch) and its label.
    pub const MARK: f32 = 20.0;
    pub const RADIO_DOT: f32 = 8.0;
    /// A check box's check and dash are drawn in a box this big.
    pub const MARK_GLYPH: f32 = 16.0;
    pub const LABEL_GAP: f32 = 12.0;
    /// Between the choices of a group, one above another.
    pub const CHOICE_GAP: f32 = 8.0;
    /// A segmented control: its height, the pill's inset from the track,
    /// and the padding at a segment's sides.
    pub const SEGMENTED: f32 = 32.0;
    pub const SEGMENT_INSET: f32 = 2.0;
    pub const SEGMENT_PAD: f32 = 12.0;
    /// Tabs: their height, the underline's thickness, and the padding at
    /// a tab's sides.
    pub const TABS: f32 = 40.0;
    pub const UNDERLINE: f32 = 2.0;
    pub const TAB_PAD: f32 = 12.0;
    /// A section rail (`02` §8): an item's height (`02` §7's smaller
    /// button), the room between its leading line and its names.
    pub const RAIL_ITEM: f32 = 32.0;
    pub const RAIL_GAP: f32 = 4.0;
    /// Sliders: their height and width unless set, the track's thickness,
    /// the thumb at rest and while dragged and the accent dot in it (at
    /// rest), a tick's dot, and the value bubble's gap above the thumb and
    /// its padding.
    pub const SLIDER: f32 = 32.0;
    pub const SLIDER_WIDTH: f32 = 240.0;
    pub const TRACK: f32 = 4.0;
    pub const THUMB: f32 = 16.0;
    pub const THUMB_DRAGGED: f32 = 20.0;
    pub const THUMB_DOT: f32 = 8.0;
    /// The dot under the pointer (Windows 11's thumb grows its middle).
    pub const THUMB_DOT_HOVER: f32 = 10.0;
    pub const TICK: f32 = 4.0;
    pub const BUBBLE_GAP: f32 = 8.0;
    pub const BUBBLE_PAD: (f32, f32) = (8.0, 4.0);
    /// A stepper: its height (its two buttons are square, their plates
    /// inset this far), and the least width of its number.
    pub const STEPPER: f32 = 32.0;
    pub const STEPPER_INSET: f32 = 2.0;
    pub const STEPPER_NUMBER: f32 = 48.0;
    /// A badge: its height and side padding.
    pub const BADGE: f32 = 20.0;
    pub const BADGE_PAD: f32 = 8.0;
    /// A chip: its height and side padding.
    pub const CHIP: f32 = 32.0;
    pub const CHIP_PAD: f32 = 12.0;
    /// A key cap: its height, its least width and its side padding.
    pub const KEY_CAP: f32 = 20.0;
    pub const KEY_CAP_PAD: f32 = 4.0;
    /// A tooltip shows after the pointer has rested this long (seconds,
    /// `02` §7); its padding, its gap from its element, its widest.
    pub const TOOLTIP_DELAY: f32 = 0.5;
    /// Once the pointer has left, a tooltip stays this long (seconds): long
    /// enough to reach a neighbour, which it then moves to.
    pub const TOOLTIP_LINGER: f32 = 0.3;
    pub const TOOLTIP_PAD: (f32, f32) = (12.0, 8.0);
    pub const TOOLTIP_GAP: f32 = 8.0;
    pub const TOOLTIP_WIDTH: f32 = 320.0;
    /// Progress: a bar's thickness, the rings' sizes and stroke.
    pub const PROGRESS: f32 = 4.0;
    pub const RING_SMALL: f32 = 20.0;
    pub const RING_LARGE: f32 = 40.0;
    pub const RING_STROKE: f32 = 2.0;
    /// A spinner shows only once a wait has lasted this long (seconds,
    /// `02` §7); the dot globe turns once and the arc rings' inner ring
    /// once in this long (seconds); a progress bar's moving part crosses
    /// it once in this long.
    pub const SPINNER_DELAY: f32 = 0.4;
    pub const SPIN: f32 = 2.4;
    pub const SWEEP: f32 = 1.6;
    /// A skeleton (and, with reduced motion, anything that waits) fades to
    /// `WAIT_DIM` and back once in this long (seconds).
    pub const WAIT_PULSE: f32 = 1.6;
    pub const WAIT_DIM: f32 = 0.5;
    /// Rows (`02` §4): two lines, one line; their padding at the sides; a
    /// group's dividers start this far from the start edge under a row with
    /// an icon, where its title starts (`02` §7), and at `ROW_PAD` under a
    /// row without one.
    pub const ROW_TWO_LINES: f32 = 56.0;
    pub const ROW_ONE_LINE: f32 = 44.0;
    pub const ROW_PAD: f32 = 20.0;
    pub const DIVIDER_INSET: f32 = 56.0;
    /// A banner's least height and padding.
    pub const BANNER: f32 = 56.0;
    pub const BANNER_PAD: f32 = 16.0;
    /// An empty state's icon well.
    pub const EMPTY_WELL: f32 = 56.0;
    /// A scroll view (`02` §7): its bar's thumb is this wide (and at least
    /// this long), this far from the view's end edge and ends; the strip
    /// along that edge that brings the bar under the pointer; how long the
    /// bar stays once the content and the pointer leave it (seconds); how
    /// far the content stretches past an end (the rubber band).
    pub const SCROLLBAR: f32 = 6.0;
    pub const SCROLLBAR_MIN: f32 = 32.0;
    pub const SCROLLBAR_INSET: f32 = 2.0;
    pub const SCROLLBAR_STRIP: f32 = 14.0;
    pub const SCROLLBAR_LINGER: f32 = 1.0;
    pub const RUBBER_BAND: f32 = 24.0;
    /// A text field: its height (as a small button's), its width unless the
    /// app sets one, the padding at its sides, where a search field's icon is from its start
    /// edge, its clear button (square), and the gap above its note.
    pub const FIELD: f32 = 32.0;
    pub const FIELD_WIDTH: f32 = 240.0;
    pub const FIELD_PAD: f32 = 12.0;
    pub const FIELD_ICON_INSET: f32 = 8.0;
    pub const FIELD_CLEAR: f32 = 24.0;
    /// A combo box's button (as the clear button) from the field's end:
    /// its chevron `FIELD_PAD` in, where a select's is.
    pub const COMBO_BUTTON_END: f32 = FIELD_PAD - (FIELD_CLEAR - MENU_ICON) / 2.0;
    pub const NOTE_GAP: f32 = 4.0;
    /// A menu (`02` §7 gives no sizes; Windows 11's): items as high as a
    /// small button, 4 DIP round them so their corners (`r.sm`) nest in
    /// the menu's (`r.md`), at least WinUI's least flyout width; the
    /// padding at an item's sides, its icon or check mark, the gap before
    /// its key hint, and a separator (a hairline, 4 DIP over and under).
    pub const MENU_ITEM: f32 = 32.0;
    pub const MENU_PAD: f32 = 4.0;
    pub const MENU_MIN: f32 = 96.0;
    pub const MENU_ITEM_PAD: f32 = 12.0;
    pub const MENU_ICON: f32 = 16.0;
    pub const MENU_HINT_GAP: f32 = 24.0;
    pub const MENU_SEPARATOR: f32 = 9.0;
    /// A menu's header (`02` §9's tray menu): a two-line row, its picture
    /// as large as the sidebar's mark.
    pub const MENU_HEADER: f32 = ROW_TWO_LINES;
    pub const MENU_MARK: f32 = 24.0;
    /// A heading over a group of a menu's items, as high as the
    /// sidebar's overlines (`02` §9: `micro` overlines).
    pub const MENU_OVERLINE: f32 = super::sidebar::OVERLINE;
    /// A dialog (`02` §7 gives no width; Windows 11's content dialog): its
    /// least and greatest width, the gap under its title, over its
    /// actions, and how many actions it may have.
    pub const DIALOG_MIN: f32 = 320.0;
    pub const DIALOG_MAX: f32 = 548.0;
    pub const DIALOG_TITLE_GAP: f32 = 8.0;
    pub const DIALOG_ACTIONS_GAP: f32 = 24.0;
    pub const DIALOG_ACTIONS: usize = 3;
    /// A command palette (`02` §8 gives none of its sizes): the entries it
    /// shows at most, as a list staggers at most this many (`02` §5).
    pub const PALETTE_ROWS: usize = 8;
    /// A sheet's width (`02` §7).
    pub const SHEET: f32 = 420.0;
    /// A toast (`02` §9): its width, its padding, the `danger` bar of a
    /// critical one, and how many show at once (as Windows' notifications).
    pub const TOAST: f32 = 360.0;
    pub const TOAST_PAD: f32 = 16.0;
    pub const TOAST_BAR: f32 = 3.0;
    pub const TOASTS: usize = 3;
    /// Its picture, in a video's shape, in the place of its icon; and how
    /// many actions a toast may have (as a dialog).
    pub const TOAST_PICTURE: (f32, f32) = (96.0, 54.0);
    pub const TOAST_ACTIONS: usize = DIALOG_ACTIONS;

    /// A colour swatch: its side; the ring round the chosen one, its width
    /// and its gap from the swatch; the gap between two swatches' rings.
    pub const SWATCH: f32 = 32.0;
    pub const SWATCH_RING: f32 = 2.0;
    pub const SWATCH_RING_GAP: f32 = 2.0;
    pub const SWATCH_GAP: f32 = 4.0;
    /// A row's colour, on the button that changes it: as tall as the
    /// switch beside it.
    pub const SWATCH_BUTTON: f32 = 24.0;
    /// The grip a setting row is dragged by to put it in order: its
    /// size; how near the view's top or foot a drag scrolls the page, and
    /// how fast at most, DIP a second.
    pub const ORDER_GRIP: (f32, f32) = (24.0, 32.0);
    pub const ORDER_EDGE: f32 = 48.0;
    pub const ORDER_SPEED: f32 = 720.0;
    /// A colour shown disabled (a swatch, the picker's square and hue) is
    /// at this opacity: still the colour, plainly not to be chosen
    /// (Windows 11 dims its accent colours so).
    pub const SWATCH_DISABLED: f32 = 0.4;
    /// The colour picker: its square's side (a field's width), the hue
    /// strip's height, the thumbs' size and the gap between its parts.
    pub const PICKER: f32 = 240.0;
    pub const HUE: f32 = 12.0;
    pub const PICKER_THUMB: f32 = 16.0;
    pub const PICKER_GAP: f32 = 12.0;
    /// How often a widget reads what its low-level hooks heard (the
    /// eyedropper, a recording hotkey field), s: once a frame.
    pub const HOOK_TICK: f32 = 0.016;
    /// A click or a key a hook took waits this long for its release, which
    /// the hook takes too, before it goes no further anyway, s.
    pub const HOOK_RELEASE: f32 = 1.0;
    /// A preview stage's width where its place does not bound it (it is
    /// 16:9).
    pub const STAGE_WIDTH: f32 = 480.0;
}

/// Charts (`02` §7 names them; their marks follow the data pages'
/// reference and Windows' Task Manager).
pub mod chart {
    /// A line's width, DIPs.
    pub const LINE: f32 = 2.0;
    /// The wash under a line: its colour at this opacity.
    pub const WASH: f32 = 0.10;
    /// The last value's dot: its radius, and the ring of the surface the
    /// chart is on round it, DIPs.
    pub const DOT: f32 = 4.0;
    pub const DOT_RING: f32 = 2.0;
    /// A sparkline's height, and its width where nothing bounds it.
    pub const SPARKLINE: f32 = 32.0;
    pub const SPARKLINE_WIDTH: f32 = 120.0;
    /// A line chart's height, and its width where nothing bounds it.
    pub const LINE_CHART: f32 = 200.0;
    pub const LINE_CHART_WIDTH: f32 = 480.0;
    /// A line chart's gridlines at most, its bottom and top included.
    pub const TICKS: usize = 5;
    /// The gap between a gridline's figure and the plot, DIPs.
    pub const TICK_GAP: f32 = 8.0;
    /// A meter's bar: its height, and its width where nothing bounds it.
    pub const METER: f32 = 8.0;
    pub const METER_WIDTH: f32 = 240.0;
    /// A gauge: across, and its arc's width, DIPs.
    pub const GAUGE: f32 = 120.0;
    pub const GAUGE_STROKE: f32 = 10.0;
    /// How much of a circle a gauge's arc takes: open at the bottom.
    pub const GAUGE_SWEEP: f32 = 0.75;
}

/// A wizard's stepper.
pub mod wizard {
    /// A step's circle across, and the gap under it to the step's name.
    pub const STEP: f32 = 24.0;
    pub const NAME_GAP: f32 = 8.0;
    /// The line from one circle to the next: its thickness, and its gap to
    /// each circle.
    pub const LINE: f32 = 2.0;
    pub const LINE_GAP: f32 = 8.0;
}

/// A window's own title bar (`02` §8).
pub mod title_bar {
    /// Its height (`02` §8).
    pub const HEIGHT: f32 = 44.0;
    /// A caption button's width (Windows 11's); it is as high as the bar.
    pub const BUTTON: f32 = 46.0;
    /// The app's mark, square, and the space before it and before the
    /// title (Windows 11's title bar).
    pub const MARK: f32 = 16.0;
    pub const PAD: f32 = 16.0;
}

/// The sidebar (`02` §8).
pub mod sidebar {
    /// Its width, DIPs.
    pub const WIDTH: f32 = 248.0;
    /// Its width collapsed: an item's icon box and its margins.
    pub const RAIL: f32 = 64.0;
    /// Its margin at each side.
    pub const PAD: f32 = 12.0;
    /// An item's height; collapsed, its width too.
    pub const ITEM: f32 = 40.0;
    /// The header's height: the title bar's.
    pub const HEADER: f32 = super::title_bar::HEIGHT;
    /// The app's mark, square.
    pub const MARK: f32 = 24.0;
    /// The bar on the chosen item's leading edge (Windows 11's navigation
    /// view): its width and height.
    pub const BAR: f32 = 3.0;
    pub const BAR_HEIGHT: f32 = 16.0;
    /// A group's overline: its height, its words at its foot.
    pub const OVERLINE: f32 = 28.0;
    /// The status dot.
    pub const DOT: f32 = 8.0;
}

/// Windows' own marks the bar draws (`04` S1.6).
pub mod windows {
    use super::Color;

    /// Start's logo, top to bottom (Muelle's Start blue).
    pub const START_TOP: Color = Color::rgb(0x66CCFF);
    pub const START_BOTTOM: Color = Color::rgb(0x0A6BF2);
}

/// The weather's pictures (`04` S3): two tones to each body, as his
/// picture (`PLAN-3/refs/looks/weather-reference.png`: the sun #FFD136 to
/// #F09B10, the cloud #F1F1F3 to #D7DAE3), the clouds a tone darker at
/// night.
pub mod weather {
    use super::Color;

    pub const SUN: Color = Color::rgb(0xFFC83A);
    pub const SUN_DEEP: Color = Color::rgb(0xF29E14);
    pub const MOON: Color = Color::rgb(0xF1E9C6);
    pub const MOON_DEEP: Color = Color::rgb(0xC9B77A);
    /// The edges and the marks on a light surface: 3:1 at least on a
    /// light bar (#EEEEEE), as `02` §1 asks of what a picture says.
    pub const SUN_DEEP_ON_LIGHT: Color = Color::rgb(0xC27000);
    pub const MOON_DEEP_ON_LIGHT: Color = Color::rgb(0x968040);
    pub const RAIN_ON_LIGHT: Color = Color::rgb(0x1F7AE0);
    pub const CLOUD: Color = Color::rgb(0xF2F4F8);
    pub const CLOUD_SHADE: Color = Color::rgb(0xCED5E0);
    pub const NIGHT_CLOUD: Color = Color::rgb(0xC9D0DC);
    pub const NIGHT_SHADE: Color = Color::rgb(0xA3ADBC);
    /// The clouds' edge on a dark surface, and on a light one.
    pub const EDGE: Color = Color::rgb(0xAAB3C2);
    pub const EDGE_ON_LIGHT: Color = Color::rgb(0x7F8A9B);
    pub const RAIN: Color = Color::rgb(0x4DA3FF);
    pub const SNOW: Color = Color::rgb(0xDCEEFF);
    pub const SNOW_ON_LIGHT: Color = Color::rgb(0x3B82C4);
    pub const FOG: Color = Color::rgb(0xB7C0CD);
}

/// A theme's halftone screen (`04` S6): the mask its dots are drawn in;
/// only where they cover counts, not the colour.
pub mod halftone {
    use super::{Color, WHITE};

    pub const MASK: Color = WHITE;
}

/// The colour picker's own colours: the ends of its square's gradients,
/// and its thumbs' ring, white edged dark so it shows on any colour.
pub mod picker {
    use super::{Color, BLACK, WHITE};

    pub const WHITE_END: Color = WHITE;
    pub const BLACK_END: Color = BLACK;
    pub const RING: Color = WHITE;
    pub const RING_EDGE: Color = BLACK.with_alpha(0.45);
    /// The dark edge of a frame around a part of the screen, which lies on
    /// white pages more often than on a picture.
    pub const FRAME_EDGE: Color = BLACK.with_alpha(0.65);
    /// The ring's width and its edge's, DIPs.
    pub const RING_WIDTH: f32 = 2.0;
    pub const RING_EDGE_WIDTH: f32 = 1.0;
}

/// Glass (`02` §3): five materials; Solid, the sixth choice, has none.
pub mod glass {
    use super::{token, Color, Part, Token, BLACK, WHITE};

    /// The one-pixel stroke just inside the border.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Edge {
        /// From `top` at the top to `bottom` at the bottom.
        Gradient {
            top: Color,
            bottom: Color,
        },
        Even(Color),
        /// Two strokes: `outer` on the border, `inner` the pixel inside it.
        Double {
            outer: Color,
            inner: Color,
        },
    }

    /// Light on the glass besides its edge.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Highlight {
        None,
        /// A thin specular arc on the top-left corner, this bright at its
        /// middle.
        Arc(Color),
        /// A soft glow along the top, fading out over the corner radius.
        Glow(Color),
        /// A faint line just inside the top edge.
        Line(Color),
        /// Liquid's lens rim (`LENS_*`).
        Lens,
    }

    /// The parameter the user may move, and between what.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Knob {
        /// Blur, DIP.
        Blur(f32, f32),
        /// Tint strength, 0–1.
        Tint(f32, f32),
    }

    /// A material.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Recipe {
        /// Backdrop blur, DIP: the Gaussian's standard deviation.
        pub blur: f32,
        /// Laid over the blurred backdrop.
        pub tint: Token,
        /// 1 leaves the colours as they are.
        pub saturation: f32,
        pub edge: Edge,
        pub highlight: Highlight,
        /// Grain laid over the tint, 0–1.
        pub noise: f32,
        pub knob: Knob,
    }

    pub const CLEAR: Recipe = Recipe {
        blur: 0.0,
        tint: token(WHITE.with_alpha(0.04), WHITE.with_alpha(0.04), Part::Own),
        saturation: 1.0,
        edge: Edge::Gradient {
            top: WHITE.with_alpha(0.22),
            bottom: WHITE.with_alpha(0.06),
        },
        highlight: Highlight::Arc(WHITE.with_alpha(0.92)),
        noise: 0.0,
        knob: Knob::Blur(0.0, 6.0),
    };

    pub const FROSTED: Recipe = Recipe {
        blur: 24.0,
        tint: token(
            Color::rgb(0x1A1A1E).with_alpha(0.38),
            WHITE.with_alpha(0.10),
            Part::Own,
        ),
        saturation: 1.4,
        edge: Edge::Even(WHITE.with_alpha(0.16)),
        highlight: Highlight::Glow(WHITE.with_alpha(0.08)),
        noise: 0.02,
        knob: Knob::Blur(12.0, 40.0),
    };

    pub const LIQUID: Recipe = Recipe {
        blur: 10.0,
        tint: token(WHITE.with_alpha(0.06), WHITE.with_alpha(0.06), Part::Own),
        saturation: 1.6,
        edge: Edge::Double {
            outer: WHITE.with_alpha(0.30),
            inner: BLACK.with_alpha(0.12),
        },
        highlight: Highlight::Lens,
        noise: 0.0,
        knob: Knob::Blur(4.0, 20.0),
    };

    pub const SATIN: Recipe = Recipe {
        blur: 48.0,
        tint: token(
            Color::rgb(0x202024).with_alpha(0.55),
            WHITE.with_alpha(0.28),
            Part::Own,
        ),
        saturation: 1.1,
        edge: Edge::Even(WHITE.with_alpha(0.10)),
        highlight: Highlight::None,
        noise: 0.03,
        knob: Knob::Blur(32.0, 64.0),
    };

    /// Smoked stays dark in the light theme too (`02` §11).
    pub const SMOKED: Recipe = Recipe {
        blur: 28.0,
        tint: token(BLACK.with_alpha(0.46), BLACK.with_alpha(0.46), Part::Own),
        saturation: 0.9,
        edge: Edge::Even(WHITE.with_alpha(0.09)),
        highlight: Highlight::Line(WHITE.with_alpha(0.05)),
        noise: 0.02,
        knob: Knob::Tint(0.30, 0.70),
    };

    /// Liquid's lens rim: a band this wide (DIP) along the border...
    pub const LENS_BAND: f32 = 6.0;
    /// ...that lets this much more light through. (`02` also has it
    /// magnify; Windows cannot: see `glass`.)
    pub const LENS_LIGHT: f32 = 0.08;

    /// Glass with no backdrop shows its tint at this opacity.
    pub const FALLBACK_OPACITY: f32 = 0.92;
}

/// Shadows (`02` §3): an ambient layer and a contact layer.
pub mod shadow {
    use super::{Color, BLACK};

    /// One layer: its blur radius and its drop (DIP), its colour.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Layer {
        pub blur: f32,
        pub y: f32,
        pub colour: Color,
    }

    pub const AMBIENT: Layer = Layer {
        blur: 24.0,
        y: 8.0,
        colour: BLACK.with_alpha(0.28),
    };

    pub const CONTACT: Layer = Layer {
        blur: 2.0,
        y: 1.0,
        colour: BLACK.with_alpha(0.40),
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_colours_are_read_per_channel() {
        let c = Color::rgb(0x7C6CFF);
        assert_eq!(
            (c.r * 255.0, c.g * 255.0, c.b * 255.0, c.a),
            (124.0, 108.0, 255.0, 1.0)
        );
    }

    #[test]
    fn text_on_a_fill_is_the_one_that_stands_out() {
        assert!((contrast(WHITE, BLACK) - 21.0).abs() < 1e-3);
        assert_eq!(contrast(DANGER, DANGER), 1.0);
        let dark = Color::rgb(0x0A0A0B);
        // White on the default accent is 3.5:1, too little for text.
        assert_eq!(text_on(ACCENT_DEFAULT), dark);
        assert_eq!(text_on(Color::rgb(0x1E1E24)), WHITE);
        for theme in [Theme::Dark, Theme::Light] {
            for c in [ACCENT_DEFAULT, status(DANGER, theme), status(OK, theme)] {
                assert!(contrast(text_on(c), c) >= 4.5, "{c:?} {theme:?}");
            }
        }
    }

    #[test]
    fn any_accent_is_seen_on_a_card() {
        for theme in [Theme::Dark, Theme::Light] {
            // Those offered are as they are, or a shade away.
            for c in ACCENT_PRESETS {
                let seen = accent_seen(c, theme);
                let away = (seen.r - c.r).abs().max((seen.g - c.g).abs());
                assert!(away.max((seen.b - c.b).abs()) < 0.02, "{c:?} {theme:?}");
            }
            assert_eq!(accent_seen(ACCENT_DEFAULT, theme), ACCENT_DEFAULT);
            for rgb in [0x000000, 0xFFFFFF, 0x101040, 0xFFF3A0, 0x7F7F7F, 0x300000] {
                let c = accent_seen(Color::rgb(rgb), theme);
                assert!(contrast(c, BG_RAISED.get(theme)) >= 3.0, "{rgb:06X}");
            }
        }
    }

    /// `top` laid over the opaque `under`.
    fn over(top: Color, under: Color) -> Color {
        let mix = |t: f32, u: f32| t * top.a + u * (1.0 - top.a);
        Color {
            r: mix(top.r, under.r),
            g: mix(top.g, under.g),
            b: mix(top.b, under.b),
            a: 1.0,
        }
    }

    #[test]
    fn text_on_a_filled_plate_keeps_its_contrast_under_the_pointer() {
        for theme in [Theme::Dark, Theme::Light] {
            for fill in [ACCENT_DEFAULT, status(DANGER, theme)] {
                let text = text_on(fill);
                let hovered = over(lift_on(fill), fill);
                assert_ne!(hovered, fill, "{theme:?}: the lift shows");
                assert!(
                    contrast(text, hovered) >= contrast(text, fill),
                    "{fill:?} {theme:?}: it moves away from its text"
                );
                assert!(contrast(text, hovered) >= 4.5, "{fill:?} {theme:?}");
            }
        }
    }

    #[test]
    fn text_on_soft_fills_reads_at_four_and_a_half_to_one() {
        // Badges, banners and chips that are on: the primary text on a
        // status or the accent at its soft strength, over a card.
        for theme in [Theme::Dark, Theme::Light] {
            let card = BG_RAISED.get(theme);
            for c in [ACCENT_DEFAULT, OK, WARN, DANGER, INFO] {
                let fill = over(soft(status(c, theme), theme), card);
                let text = TEXT_PRIMARY.get(theme);
                assert!(contrast(text, fill) >= 4.5, "{c:?} {theme:?}");
            }
        }
    }

    #[test]
    fn a_colour_over_a_theme_is_as_light_as_the_secondary_text() {
        let enough = luminance(TEXT_SECONDARY.get(Theme::Dark));
        for c in [DANGER, WARN, OK, TEXT_TERTIARY.get(Theme::Dark)] {
            let seen = over_theme(c);
            assert!(luminance(seen) >= enough, "{c:?}");
            // What is light enough stays as it is.
            assert_eq!(seen == c, luminance(c) >= enough, "{c:?}");
        }
        assert_eq!(over_theme(Color::rgb(0x000000)).a, 1.0);
        // The danger colour is still a red.
        let red = over_theme(DANGER);
        assert!(red.r > red.g + 0.25 && red.r > red.b + 0.25, "{red:?}");
    }

    #[test]
    fn in_a_contrast_theme_every_colour_is_the_system_s() {
        let night = System {
            window: Color::rgb(0x202020),
            text: Color::rgb(0xFFFFFF),
            faint: Color::rgb(0xA6A6A6),
            chosen: Color::rgb(0x8EE3F0),
        };
        let desert = System {
            window: Color::rgb(0xFFFAEF),
            text: Color::rgb(0x3D3D3D),
            faint: Color::rgb(0x676767),
            chosen: Color::rgb(0x903909),
        };
        assert_eq!(night.theme(), Theme::Dark);
        assert_eq!(desert.theme(), Theme::Light);
        assert_eq!(system(), None);
        for s in [night, desert] {
            assert!(set_system(Some(s)));
            assert!(!set_system(Some(s)), "the same again is no change");
            // Whichever theme a part is drawn in, also one that is always
            // dark.
            for theme in [Theme::Dark, Theme::Light] {
                for ground in [BG_BASE, BG_RAISED, BG_OVERLAY, BG_INSET] {
                    assert_eq!(ground.get(theme), s.window);
                }
                for ink in [TEXT_PRIMARY, TEXT_SECONDARY, LINE_SUBTLE, LINE_STRONG] {
                    assert_eq!(ink.get(theme), s.text);
                }
                assert_eq!(TEXT_TERTIARY.get(theme), s.faint);
                // What is filled as a line is drawn keeps its text and its
                // knob in sight.
                for fill in [FILL_SUBTLE, FILL_STRONG] {
                    let ground = over(fill.get(theme), s.window);
                    assert!(contrast(s.text, ground) >= 4.5, "{theme:?}");
                }
                assert_eq!(accent_seen(ACCENT_DEFAULT, theme), s.chosen);
                assert_eq!(status(DANGER, theme), s.text);
                let chosen = over(accent_soft(s.chosen, theme), s.window);
                assert!(contrast(s.text, chosen) >= 4.5, "{theme:?}");
            }
        }
        assert!(set_system(None));
        assert_eq!(BG_BASE.get(Theme::Dark), BG_BASE.dark);
        assert_eq!(status(DANGER, Theme::Dark), DANGER);
    }

    #[test]
    fn spacing_tokens_are_on_the_scale() {
        for v in [space::PAGE_GUTTER, space::CARD_PADDING, space::CARD_GAP] {
            assert!(space::SCALE.contains(&v), "{v}");
        }
    }
}
