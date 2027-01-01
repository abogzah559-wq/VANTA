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

/// A column of a page's groups is at most this wide (`02` §8).
pub const PAGE_MAX: f32 = 880.0;

/// A large window has room for more columns than one: none is narrower,
/// and there are no more of them than this.
pub const COLUMN_MIN: f32 = 600.0;
pub const PAGE_COLUMNS: usize = 3;

/// The performance overlay's plate (`04` S5.2, S5.3): the same table for
/// every template, as the plan gives one padding for the plate.
pub mod overlay {
    use std::time::Duration;

    /// At the top of the screen and no further than this from its middle
    /// (DIPs), its readings sit in the island when that is on.
    pub const IN_ISLAND: u16 = 48;
    /// New readings fade in once the plate has gone this far to their
    /// size.
    pub const CONTENT_AT: f32 = 0.6;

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

/// The island (`04` S4, the round of 2027-01): a pill hanging from the top
/// edge of the main screen that springs into a panel. Measured on the
/// three pictures of the reference, made smaller to a panel 480 DIPs wide.
pub mod island {
    use std::time::Duration;

    use vanta_ui::tokens::Color;

    /// The pill at rest: as high, its corners, the least it is wide, and
    /// the room between its ends and what it shows.
    pub const PILL: f32 = 30.0;
    pub const PILL_RADIUS: f32 = 15.0;
    pub const PILL_MIN: f32 = 96.0;
    pub const PILL_PAD: f32 = 12.0;
    /// Between its parts, and the line between the overlay's readings and
    /// its own.
    pub const PILL_GAP: f32 = 10.0;
    pub const PILL_LINE: f32 = 14.0;
    /// Its artwork and faces, and how much of a face the next one covers.
    pub const SMALL: f32 = 18.0;
    pub const SMALL_RADIUS: f32 = 5.0;
    pub const SMALL_OVER: f32 = 5.0;
    /// Between its faces and the number of the others.
    pub const SMALL_GAP: f32 = 3.0;
    /// The faces it shows; more are a number.
    pub const SMALL_FACES: usize = 3;
    /// A panel that closes looks closed after this long, and is: its spring
    /// still settles, by less than can be seen.
    pub const CLOSED_AFTER: Duration = Duration::from_millis(360);
    /// How far past its end a spring of the pill may go.
    pub const PILL_OVER: f32 = 8.0;
    /// The curve from the screen's edge into its sides.
    pub const EAR: f32 = 10.0;
    /// The panel's width, its corners, the room at its sides.
    pub const WIDTH: f32 = 480.0;
    pub const RADIUS: f32 = 28.0;
    pub const PAD: f32 = 20.0;
    /// Each page's height: music with the track's place in it and without,
    /// a call, a message; the tallest.
    pub const MUSIC: f32 = 156.0;
    pub const MUSIC_SHORT: f32 = 124.0;
    pub const CALL: f32 = 204.0;
    pub const MESSAGE: f32 = 88.0;
    pub const TALLEST: f32 = CALL;
    /// Room round the panel in its window, for its spring past the end.
    pub const MARGIN: f32 = 16.0;
    /// The row of tabs: their top and first one's side, and each tab.
    pub const TABS_TOP: f32 = 10.0;
    pub const TABS_SIDE: f32 = 14.0;
    pub const TAB: (f32, f32) = (38.0, 28.0);
    pub const TAB_GAP: f32 = 4.0;
    pub const TAB_ICON: f32 = 17.0;
    /// The plate under the tab in front, and under a button.
    pub const TAB_FILL: Color = vanta_ui::tokens::WHITE.with_alpha(0.16);
    pub const KEY_FILL: Color = vanta_ui::tokens::WHITE.with_alpha(0.13);
    /// Text beside the main text, and what cannot be used now: how much of
    /// the main text's colour.
    pub const SOFT: f32 = 0.70;
    pub const FAINT: f32 = 0.35;
    /// The artwork and its corners.
    pub const ART: f32 = 62.0;
    pub const ART_RADIUS: f32 = 12.0;
    pub const ART_TOP: f32 = 48.0;
    /// The three media buttons, and the signs on them.
    pub const MEDIA: f32 = 42.0;
    pub const SIGN: f32 = 17.0;
    pub const SIGN_MAIN: f32 = 22.0;
    /// The track's place: the row's top and height, the bar, and the times'
    /// room at its ends.
    pub const SEEK_TOP: f32 = 120.0;
    pub const SEEK_HIGH: f32 = 24.0;
    pub const SEEK_BAR: f32 = 5.0;
    pub const SEEK_BAR_OVER: f32 = 8.0;
    pub const SEEK_TIME: f32 = 46.0;
    /// A key moves it this far.
    pub const SEEK_STEP: f64 = 5.0;
    /// The people in a call: each one's room, their picture's radius and
    /// middle, the ring of whoever speaks, and the name's top.
    pub const PERSON: f32 = 76.0;
    pub const PERSON_RADIUS: f32 = 23.0;
    pub const PERSON_MIDDLE: f32 = 30.0;
    pub const PERSON_TOP: f32 = 44.0;
    pub const PERSON_HIGH: f32 = 82.0;
    pub const PEOPLE: usize = 4;
    pub const RING: f32 = 3.0;
    pub const RING_OUT: f32 = 27.5;
    pub const NAME_TOP: f32 = 62.0;
    pub const SPEAKS: Color = Color::rgb(0x3BD981);
    /// The call's clock of dots: its room, and a dot's.
    pub const CLOCK: (f32, f32) = (104.0, 32.0);
    pub const DOT: f32 = 4.0;
    /// The call's three buttons.
    pub const CALL_TOP: f32 = 140.0;
    pub const CALL_KEY: f32 = 44.0;
    pub const CALL_GAP: f32 = 10.0;
    pub const LEAVE: Color = Color::rgb(0xDC4F57);
    /// Discord's colour, and the green of its other end behind a call.
    pub const BLURPLE: Color = Color::rgb(0x5865F2);
    pub const CALL_START: Color = Color::rgb(0x5457C4);
    pub const CALL_END: Color = Color::rgb(0x35945A);
    /// Someone without a picture.
    pub const NO_PICTURE: Color = Color::rgb(0x5B5E6B);
    /// A message's picture, its ring, and the badge at its corner.
    pub const SENDER: f32 = 24.0;
    pub const SENDER_RING: f32 = 27.0;
    pub const BADGE: f32 = 11.0;
    /// The colour behind a page is no lighter than this: white text reads
    /// on it.
    pub const TINT_LIGHT: f32 = 0.31;
    /// A line that is too long for its place: a gap between its end and
    /// its next beginning, DIPs; a rest before it runs, seconds; DIPs a
    /// second.
    pub const RUN_GAP: f32 = 40.0;
    pub const RUN_REST: f32 = 2.0;
    pub const RUN_SPEED: f32 = 32.0;
    /// The pages fade in once the growth has gone this far (`04`).
    pub const CONTENT_AT: f32 = 0.45;
    /// Opened by the pointer, it closes this long after the pointer left
    /// it (the reference's).
    pub const LEAVE_AFTER: Duration = Duration::from_millis(420);
    /// What counts seconds is drawn again this often.
    pub const TICK: Duration = Duration::from_secs(1);
    /// A message stays this long; one that waited longer for the open
    /// panel to close is not shown any more.
    pub const MESSAGE_FOR: Duration = Duration::from_secs(5);
    pub const MESSAGE_OLD: Duration = Duration::from_secs(20);
    /// The live bars while a track plays: how many, each this wide and
    /// apart, this high at most, and one bounce this long (seconds).
    pub const BARS: usize = 4;
    pub const BAR: f32 = 2.5;
    pub const BAR_GAP: f32 = 2.0;
    pub const BARS_HIGH: f32 = 13.0;
    pub const BOUNCE: f32 = 0.9;
}
