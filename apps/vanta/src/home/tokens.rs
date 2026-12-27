//! The app's own measures (`02` §8, §9; `01` §4); the rest are `vanta-ui`'s
//! tokens.

use std::time::Duration;

/// The settings window's client area at first, and the smallest the user
/// may size it to (`02` §8).
pub const WINDOW: (f32, f32) = (1120.0, 740.0);
pub const WINDOW_MIN: (f32, f32) = (920.0, 600.0);

/// The tray icon's menu is this wide (`02` §9).
pub const TRAY_MENU: f32 = 280.0;

/// The settings window is destroyed this long after it closed (`01` §4),
/// and with the last surface gone the UI's device and fonts go too.
pub const RELEASE_AFTER: Duration = Duration::from_secs(30);

/// A page's content is at most this wide, centred in the room beside the
/// sidebar (`02` §8).
pub const PAGE_MAX: f32 = 880.0;

/// The performance overlay's plate (`04` S5.2, S5.3): the same table for
/// every template, as the plan gives one padding for the plate.
pub mod overlay {
    use std::time::Duration;

    /// The room round the readings, and nothing more (S5.2).
    pub const PAD_X: f32 = 8.0;
    pub const PAD_Y: f32 = 5.0;
    /// Between a label and its first number; between a number and its
    /// unit (or the arrow before it); between two numbers of a cell.
    pub const LABEL_GAP: f32 = 4.0;
    pub const UNIT_GAP: f32 = 2.0;
    /// Between a number and a unit that is a word (W, Mb/s, واط): a word
    /// space, as such units are written (a sign, % or °C, keeps the
    /// unit's gap).
    pub const WORD_GAP: f32 = 4.0;
    pub const PART_GAP: f32 = 8.0;
    /// Each side of the line between two cells (or two columns).
    pub const CELL_GAP: f32 = 8.0;
    /// Between two rows of a column; between its labels and its values.
    pub const ROW_GAP: f32 = 4.0;
    pub const COLUMN_GAP: f32 = 12.0;
    /// A separator is this share of the plate's height (S5.3).
    pub const SEPARATOR: f32 = 0.4;
    /// The frame-time graph: a minute, a DIP a second.
    pub const GRAPH_WIDTH: f32 = 60.0;
    /// The bar: a strip this high (S5.3).
    pub const BAR_HEIGHT: f32 = 24.0;
    /// The notch: its free corners (`r.lg`) and the curves into the edge
    /// at its shoulders (S5.3).
    pub const NOTCH_RADIUS: f32 = vanta_ui::tokens::radius::LG;
    pub const SHOULDER: f32 = 8.0;
    /// Each shoulder reaches this far over the plate's side, so the
    /// plate's edge line does not show where they join.
    pub const SHOULDER_OVER: f32 = 2.0;
    /// A plate not fused to the edge stands this far from it (the island's
    /// 6 DIP from the top, S5.3).
    pub const EDGE_GAP: f32 = 6.0;
    /// Low-impact: the shortcut shows the plate this long (S5.6).
    pub const SHOWN_FOR: Duration = Duration::from_secs(3);
    /// The island's focus timer ended a phase (`04` S4): an outline of the
    /// accent this wide (DIP, the hold ring's) shows twice round the plate
    /// in this long (seconds).
    pub const PULSE_STROKE: f32 = vanta_ui::tokens::micro::HOLD_RING;
    pub const PULSE_FOR: f32 = 1.2;
}

/// The island's panel (`04` S4): the reference's 301 DIP wide, and as tall
/// as `02`'s 32 DIP controls need for its fullest page (the reference's
/// 120 holds its own smaller controls); every page is as tall, so the
/// panel only cross-fades when it turns.
pub mod island {
    use std::time::Duration;

    use vanta_ui::tokens::{radius, space};

    /// The panel's width, DIPs.
    pub const WIDTH: f32 = 301.0;
    /// The page's room in it: above; each side (the page turners, 32
    /// DIPs, and their edge); below (the settings button and the dots).
    pub const PAD_TOP: f32 = space::SCALE[3];
    pub const PAD_SIDE: f32 = 36.0;
    pub const PAD_BOTTOM: f32 = space::SCALE[8];
    /// The page: four rows of controls, two gaps of 4 and one of 8.
    pub const CONTENT: f32 = 144.0;
    pub const HEIGHT: f32 = PAD_TOP + CONTENT + PAD_BOTTOM;
    /// The page's width.
    pub const INNER: f32 = WIDTH - 2.0 * PAD_SIDE;
    /// The turners' and the settings button's room from the panel's edge.
    pub const EDGE: f32 = space::SCALE[0];
    /// Room round the panel in its window, for its spring past the end.
    pub const MARGIN: f32 = space::SCALE[2];
    /// The pages fade in once the growth has gone this far (`04`).
    pub const CONTENT_AT: f32 = 0.6;
    /// Opened by the pointer, it closes this long after the pointer left
    /// it (the reference's).
    pub const LEAVE_AFTER: Duration = Duration::from_millis(420);
    /// A page that counts seconds is drawn again this often.
    pub const TICK: Duration = Duration::from_secs(1);
    /// The microphone's level is read this often while it shows.
    pub const METER_EVERY: Duration = Duration::from_millis(50);
    /// The microphone's level a sample shows, of 1.
    pub const SAMPLE_LEVEL: f64 = 0.4;
    /// The System page's sparklines: a reading a second, a minute.
    pub const HISTORY: usize = 60;
    /// The cover, DIPs, and its corners.
    pub const ART: f32 = 52.0;
    pub const ART_RADIUS: f32 = radius::XS;
    /// The track's times beside its scrubber.
    pub const TIME: f32 = 40.0;
    /// The page dots: across, apart, their middle above the panel's foot.
    pub const DOT: f32 = 6.0;
    pub const DOT_GAP: f32 = 6.0;
    /// The page in front's dot, drawn longer (the reference's).
    pub const DOT_CURRENT: f32 = 16.0;
    /// Where a slider's track starts in its row: after the row's 32-DIP
    /// button, a gap, and the thumb's half (the track is inset by it).
    pub const TRACK_START: f32 = 32.0 + space::SCALE[2] + vanta_ui::tokens::widget::THUMB / 2.0;
    pub const DOTS_FROM_FOOT: f32 = 10.0;
    /// The page's name over the dots, and the settings button beside it:
    /// their middle above the panel's foot.
    pub const NAME_FROM_FOOT: f32 = 26.0;
    /// The live bars while a track plays: how many, each this wide and
    /// apart, this high at most, and one bounce this long (seconds).
    pub const BARS: usize = 3;
    pub const BAR: f32 = 3.0;
    pub const BAR_GAP: f32 = 2.0;
    pub const BARS_HIGH: f32 = 12.0;
    pub const BOUNCE: f32 = 0.9;
    /// A figure after a slider (a volume's percent).
    pub const FIGURE: f32 = 36.0;
    /// A device's row; its battery bar's length and thickness.
    pub const DEVICE_ROW: f32 = 36.0;
    pub const BATTERY_BAR: f32 = 40.0;
    pub const BATTERY_THICK: f32 = 4.0;
    /// Below this share a battery is drawn as low (the reference's red).
    pub const BATTERY_LOW: u8 = 20;
    /// The focus timer's ring.
    pub const RING: f32 = 96.0;
    /// Between the ring and its buttons.
    pub const RING_GAP: f32 = space::SCALE[3];
    /// A System row: its height (a caption over a title); its line's
    /// size.
    pub const TILE: f32 = 40.0;
    pub const TILE_LINE: f32 = 24.0;
    pub const LINE_WIDTH: f32 = 96.0;
}
