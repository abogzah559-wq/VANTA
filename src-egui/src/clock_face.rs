//! VANTA's clock for the taskbar, as a drawing: what the time and the date
//! say for the chosen options, and where each piece goes for each style. The
//! result is an SVG picture (`clock_draw` turns it into pixels), so this
//! part is plain arithmetic and text, tested anywhere.

use serde::{Deserialize, Serialize};

/// The clock's shapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Style {
    /// A large time, the date under it and a bar of colour beside them.
    #[default]
    Big,
    /// The hour and the minute on two cards that flip.
    Flip,
    /// Time and date on one line.
    Line,
    /// A large thin time with a small date.
    Thin,
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Big, Style::Flip, Style::Line, Style::Thin];

    pub fn name(self) -> &'static str {
        match self {
            Style::Big => "Big",
            Style::Flip => "Flip",
            Style::Line => "One line",
            Style::Thin => "Thin",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Calendar {
    #[default]
    Gregorian,
    Hijri,
}

/// How the date is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DateForm {
    /// "Saturday 5 December".
    #[default]
    Long,
    /// "5 December".
    Short,
    /// "5/12/2026".
    Numbers,
    /// No date.
    Hidden,
}

impl DateForm {
    pub const ALL: [DateForm; 4] = [
        DateForm::Long,
        DateForm::Short,
        DateForm::Numbers,
        DateForm::Hidden,
    ];
}

/// The typeface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Font {
    /// Bahnschrift: wide geometric figures.
    #[default]
    Geometric,
    /// Segoe UI Variable, Windows 11's own.
    Modern,
    /// Thmanyah, when it is installed on this PC.
    Thmanyah,
    /// Cascadia Mono: every figure the same width.
    Mono,
    /// Georgia: figures with serifs.
    Serif,
}

/// How heavy the figures are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Weight {
    /// The face's own.
    #[default]
    Auto,
    Light,
    Regular,
    Bold,
    Heavy,
}

impl Weight {
    /// 100 to 900, when the face's own is not kept.
    pub fn value(self) -> Option<u32> {
        match self {
            Weight::Auto => None,
            Weight::Light => Some(300),
            Weight::Regular => Some(400),
            Weight::Bold => Some(700),
            Weight::Heavy => Some(900),
        }
    }
}

/// Where the bar of colour stands beside the big clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BarSide {
    /// On the side of the screen's edge.
    #[default]
    Outer,
    /// On the side of the apps.
    Inner,
    Hidden,
}

impl Font {
    /// The families asked for, first found wins; Segoe UI carries the
    /// Arabic letters the first ones lack.
    pub fn families(self) -> &'static str {
        match self {
            Font::Geometric => "Bahnschrift, Segoe UI Variable Display, Segoe UI",
            Font::Modern => "Segoe UI Variable Display, Segoe UI",
            Font::Thmanyah => {
                "Thmanyah Sans, Thmanyah Serif Display, Segoe UI Variable Display, Segoe UI"
            }
            Font::Mono => "Cascadia Mono, Consolas, Segoe UI",
            Font::Serif => "Georgia, Times New Roman, Segoe UI",
        }
    }
}

/// The clock as the user set it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    pub style: Style,
    /// 24 hours (not Windows' own setting: the user's choice here).
    pub hour24: bool,
    pub seconds: bool,
    /// "AM"/"PM" beside a 12-hour time.
    pub ampm: bool,
    pub calendar: Calendar,
    pub date: DateForm,
    /// `None`: white on a dark taskbar, near-black on a light one.
    pub time_colour: Option<[u8; 3]>,
    pub date_colour: Option<[u8; 3]>,
    pub bar_colour: [u8; 3],
    pub font: Font,
    /// The time's size: 0.8 to 1.3 of the face's own.
    pub size: f32,
    /// The date's size, apart from the time's: 0.7 to 1.4 of the face's own.
    pub date_size: f32,
    pub weight: Weight,
    /// The room between the time and the date, in points (0 to 12).
    pub spacing: f32,
    /// The date above the time (below it otherwise).
    pub date_first: bool,
    pub bar: BarSide,
    /// The bar's thickness in points (2 to 6).
    pub bar_width: f32,
    /// A soft plate behind the clock.
    pub plate: bool,
    /// `None`: dark on a dark taskbar, light on a light one.
    pub plate_colour: Option<[u8; 3]>,
}

/// The room between the time and the date as the faces were first drawn.
pub const SPACING: f32 = 6.5;

impl Default for Clock {
    fn default() -> Self {
        Clock {
            style: Style::Big,
            hour24: false,
            seconds: false,
            ampm: true,
            calendar: Calendar::Gregorian,
            date: DateForm::Long,
            time_colour: None,
            date_colour: None,
            bar_colour: [124, 108, 255],
            font: Font::Geometric,
            size: 1.0,
            date_size: 1.0,
            weight: Weight::Auto,
            spacing: SPACING,
            date_first: false,
            bar: BarSide::Outer,
            bar_width: 3.0,
            plate: false,
            plate_colour: None,
        }
    }
}

/// A moment, in the user's own time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Now {
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    /// 0 = Monday.
    pub weekday: u32,
    pub day: u32,
    /// 1 = January.
    pub month: u32,
    pub year: i32,
    /// The same day in the Hijri calendar (day, month, year), when known.
    pub hijri: Option<(u32, u32, i32)>,
}

const DAYS_EN: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const DAYS_AR: [&str; 7] = [
    "الاثنين",
    "الثلاثاء",
    "الأربعاء",
    "الخميس",
    "الجمعة",
    "السبت",
    "الأحد",
];
const MONTHS_EN: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_AR: [&str; 12] = [
    "يناير",
    "فبراير",
    "مارس",
    "أبريل",
    "مايو",
    "يونيو",
    "يوليو",
    "أغسطس",
    "سبتمبر",
    "أكتوبر",
    "نوفمبر",
    "ديسمبر",
];
const HIJRI_EN: [&str; 12] = [
    "Muharram",
    "Safar",
    "Rabi I",
    "Rabi II",
    "Jumada I",
    "Jumada II",
    "Rajab",
    "Sha'ban",
    "Ramadan",
    "Shawwal",
    "Dhu al-Qi'dah",
    "Dhu al-Hijjah",
];
const HIJRI_AR: [&str; 12] = [
    "محرم",
    "صفر",
    "ربيع الأول",
    "ربيع الآخر",
    "جمادى الأولى",
    "جمادى الآخرة",
    "رجب",
    "شعبان",
    "رمضان",
    "شوال",
    "ذو القعدة",
    "ذو الحجة",
];

/// The hour as shown: 0–23, or 1–12.
pub fn shown_hour(c: &Clock, now: &Now) -> u32 {
    if c.hour24 {
        now.hour
    } else {
        match now.hour % 12 {
            0 => 12,
            h => h,
        }
    }
}

/// The time's figures: "9:05", "21:05", "9:05:30".
pub fn time_text(c: &Clock, now: &Now) -> String {
    let h = shown_hour(c, now);
    let head = if c.hour24 {
        format!("{h:02}:{:02}", now.minute)
    } else {
        format!("{h}:{:02}", now.minute)
    };
    if c.seconds {
        format!("{head}:{:02}", now.second)
    } else {
        head
    }
}

/// "AM"/"PM" (or their Arabic letters) when the clock shows them.
pub fn ampm_text(c: &Clock, now: &Now, arabic: bool) -> Option<&'static str> {
    (!c.hour24 && c.ampm).then_some(match (now.hour < 12, arabic) {
        (true, false) => "AM",
        (false, false) => "PM",
        (true, true) => "ص",
        (false, true) => "م",
    })
}

/// The date as the options ask; empty when it is hidden.
pub fn date_text(c: &Clock, now: &Now, arabic: bool) -> String {
    let (day, month, year, names) = match (c.calendar, now.hijri) {
        (Calendar::Hijri, Some((d, m, y))) => (d, m, y, if arabic { &HIJRI_AR } else { &HIJRI_EN }),
        _ => (
            now.day,
            now.month,
            now.year,
            if arabic { &MONTHS_AR } else { &MONTHS_EN },
        ),
    };
    let month_name = names[(month.clamp(1, 12) - 1) as usize];
    let weekday = if arabic { DAYS_AR } else { DAYS_EN }[(now.weekday % 7) as usize];
    match c.date {
        DateForm::Long => format!("{weekday} {day} {month_name}"),
        DateForm::Short => format!("{day} {month_name}"),
        DateForm::Numbers => format!("{day}/{month}/{year}"),
        DateForm::Hidden => String::new(),
    }
}

/// How a piece of text is set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Type {
    pub size: f32,
    /// 100 to 900.
    pub weight: u32,
}

/// The finished drawing: `width` × `height` points, and what is in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub width: f32,
    pub height: f32,
    /// SVG elements, without the outer `<svg>`.
    pub body: String,
}

impl Face {
    /// The whole SVG picture.
    pub fn svg(&self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">{}</svg>",
            self.body,
            w = self.width,
            h = self.height
        )
    }
}

/// What the drawing needs from outside: the words' language, which side
/// the taskbar's corner is on, whether the taskbar is light, and how wide a
/// piece of text comes out.
pub struct Setting<'a> {
    pub arabic: bool,
    /// The clock sits at the left end of the taskbar (a right-to-left
    /// Windows): the bar and the text's edge turn to that side.
    pub at_left: bool,
    pub light_taskbar: bool,
    pub families: &'a str,
    pub measure: &'a dyn Fn(&str, Type) -> f32,
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The taskbar's height the faces are laid out for, in points.
pub const HEIGHT: f32 = 48.0;
/// Room left clear at each end of a face.
const PAD: f32 = 10.0;

struct Pen<'a> {
    s: &'a Setting<'a>,
    body: String,
}

impl Pen<'_> {
    /// Text whose left edge is at `x` and whose baseline is at `y`.
    fn text(&mut self, x: f32, y: f32, text: &str, t: Type, fill: &str, opacity: f32) {
        self.text_at(x, y, text, t, fill, opacity, "start");
    }

    fn text_mid(&mut self, x: f32, y: f32, text: &str, t: Type, fill: &str, extra: &str) {
        self.body.push_str(&format!(
            "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\" fill=\"{fill}\" text-anchor=\"middle\" {extra}>{}</text>",
            self.s.families,
            t.size,
            t.weight,
            escape(text)
        ));
    }

    #[allow(clippy::too_many_arguments)]
    fn text_at(
        &mut self,
        x: f32,
        y: f32,
        text: &str,
        t: Type,
        fill: &str,
        opacity: f32,
        anchor: &str,
    ) {
        self.body.push_str(&format!(
            "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\" fill=\"{fill}\" fill-opacity=\"{opacity}\" text-anchor=\"{anchor}\">{}</text>",
            self.s.families,
            t.size,
            t.weight,
            escape(text)
        ));
    }

    fn wide(&self, text: &str, t: Type) -> f32 {
        if text.is_empty() {
            0.0
        } else {
            (self.s.measure)(text, t)
        }
    }
}

/// The widest the time can be at this type: every figure the widest one.
fn widest_time(c: &Clock) -> &'static str {
    match (c.hour24, c.seconds) {
        (true, false) => "00:00",
        (true, true) => "00:00:00",
        (false, false) => "10:00",
        (false, true) => "10:00:00",
    }
}

/// How far a card's flap has turned: 0 (the old figures) to 1 (the new).
#[derive(Debug, Clone, PartialEq)]
pub struct Flip {
    /// The figures before the change, per card ("09", "41").
    pub from: Vec<String>,
    pub progress: f32,
}

/// The clock's drawing for `now`.
pub fn face(c: &Clock, now: &Now, s: &Setting, flip: Option<&Flip>) -> Face {
    let k = c.size.clamp(0.8, 1.3);
    // The date's own size, whatever the time's.
    let kd = c.date_size.clamp(0.7, 1.4);
    let heavy = |own: u32| c.weight.value().unwrap_or(own);
    // The smaller words follow a chosen weight two steps lighter.
    let lighter = |own: u32| {
        c.weight
            .value()
            .map_or(own, |w| w.saturating_sub(200).clamp(300, 600))
    };
    let ink = if s.light_taskbar {
        [24, 24, 28]
    } else {
        [255, 255, 255]
    };
    let time_fill = hex(c.time_colour.unwrap_or(ink));
    let date_fill = hex(c.date_colour.unwrap_or(ink));
    let date_dim = if c.date_colour.is_some() { 1.0 } else { 0.72 };
    let time = time_text(c, now);
    let ampm = ampm_text(c, now, s.arabic);
    let date = date_text(c, now, s.arabic);
    let mut pen = Pen {
        s,
        body: String::new(),
    };
    // Lays text out from the taskbar's corner inwards: `from_edge` is the
    // distance of its near side from the face's edge on that corner.
    let place = |width: f32, from_edge: f32, w: f32| {
        if s.at_left {
            from_edge
        } else {
            width - from_edge - w
        }
    };
    match c.style {
        Style::Big | Style::Thin => {
            let thin = c.style == Style::Thin;
            let tt = Type {
                size: if thin { 25.0 } else { 22.0 } * k,
                weight: heavy(if thin { 300 } else { 700 }),
            };
            let at = Type {
                size: 10.5 * k,
                weight: lighter(if thin { 400 } else { 600 }),
            };
            let dt = Type {
                size: 11.0 * kd,
                weight: lighter(if thin { 300 } else { 500 }),
            };
            let gap = 4.0 * k;
            let time_w = pen.wide(widest_time(c), tt);
            let ampm_w = ampm.map_or(0.0, |a| pen.wide(a, at) + gap);
            let date_w = pen.wide(&date, dt);
            let bar_w = c.bar_width.clamp(2.0, 6.0);
            let side = if thin { BarSide::Hidden } else { c.bar };
            let bar = if side == BarSide::Hidden {
                0.0
            } else {
                bar_w + 8.0 * k
            };
            let inner = (time_w + ampm_w).max(date_w);
            let width = (PAD * 2.0 + bar + inner).ceil();
            let two_lines = !date.is_empty();
            // The two lines as one block, centred in the taskbar's height;
            // figures stand about 0.72 of their size tall.
            let (th, dh) = (tt.size * 0.72, dt.size * 0.74);
            let room = c.spacing.clamp(0.0, 12.0);
            let block_h = if two_lines { th + room + dh } else { th };
            let top = (HEIGHT - block_h) / 2.0;
            let (time_y, date_y) = match (two_lines, c.date_first) {
                (false, _) => (top + th, 0.0),
                (true, false) => (top + th, top + block_h),
                (true, true) => (top + block_h, top + dh),
            };
            plate(&mut pen.body, c, s, width, block_h);
            if side != BarSide::Hidden {
                let h = (block_h + 1.0).min(HEIGHT - 8.0);
                let from_edge = if side == BarSide::Outer {
                    PAD
                } else {
                    PAD + inner + 8.0 * k
                };
                let x = place(width, from_edge, bar_w);
                pen.body.push_str(&format!(
                    "<rect x=\"{x:.2}\" y=\"{:.2}\" width=\"{bar_w}\" height=\"{h:.2}\" rx=\"{:.2}\" fill=\"{}\"/>",
                    (HEIGHT - h) / 2.0,
                    bar_w / 2.0,
                    hex(c.bar_colour)
                ));
            }
            // The time's own width, so it hugs the bar whatever the figures.
            let now_w = pen.wide(&time, tt);
            let edge = if side == BarSide::Outer {
                PAD + bar
            } else {
                PAD
            };
            // Figures first from the left; the letters of AM/PM follow them
            // in an English clock and lead them in an Arabic one.
            let lead = ampm.is_some() && s.arabic;
            let block = now_w + ampm_w;
            let x0 = place(width, edge, block);
            let (time_x, ampm_x) = if lead {
                (x0 + ampm_w, x0)
            } else {
                (x0, x0 + now_w + gap)
            };
            pen.text(time_x, time_y, &time, tt, &time_fill, 1.0);
            if let Some(a) = ampm {
                pen.text(ampm_x, time_y, a, at, &time_fill, 0.8);
            }
            if two_lines {
                let x = place(width, edge, date_w);
                pen.text(x, date_y, &date, dt, &date_fill, date_dim);
            }
            Face {
                width,
                height: HEIGHT,
                body: pen.body,
            }
        }
        Style::Line => {
            let tt = Type {
                size: 14.5 * k,
                weight: heavy(700),
            };
            let dt = Type {
                size: 12.5 * kd,
                weight: lighter(500),
            };
            let gap = (8.0 + (c.spacing.clamp(0.0, 12.0) - SPACING)).max(3.0) * k;
            let time_w = pen.wide(widest_time(c), tt);
            let now_w = pen.wide(&time, tt);
            let ampm_w = ampm.map_or(0.0, |a| pen.wide(a, dt) + 4.0 * k);
            let date_w = pen.wide(&date, dt);
            let dot = if date.is_empty() {
                0.0
            } else {
                gap * 2.0 + 3.0
            };
            let width = (PAD * 2.0 + time_w + ampm_w + dot + date_w).ceil();
            let y = HEIGHT / 2.0 + tt.size * 0.36;
            plate(&mut pen.body, c, s, width, tt.size * 0.72);
            // From the corner inwards: time, AM/PM, a dot, the date.
            let block = now_w + ampm_w;
            let x0 = place(width, PAD, block);
            let lead = ampm.is_some() && s.arabic;
            let (time_x, ampm_x) = if lead {
                (x0 + ampm_w, x0)
            } else {
                (x0, x0 + now_w + 4.0 * k)
            };
            pen.text(time_x, y, &time, tt, &time_fill, 1.0);
            if let Some(a) = ampm {
                pen.text(ampm_x, y, a, dt, &time_fill, 0.8);
            }
            if !date.is_empty() {
                let dot_x = place(width, PAD + time_w + ampm_w + gap, 3.0);
                pen.body.push_str(&format!(
                    "<circle cx=\"{:.2}\" cy=\"{:.2}\" r=\"1.5\" fill=\"{}\"/>",
                    dot_x + 1.5,
                    HEIGHT / 2.0,
                    hex(c.bar_colour)
                ));
                let x = place(width, PAD + time_w + ampm_w + dot, date_w);
                pen.text(x, y - 0.5, &date, dt, &date_fill, date_dim);
            }
            Face {
                width,
                height: HEIGHT,
                body: pen.body,
            }
        }
        Style::Flip => {
            let mut parts = vec![
                if c.hour24 {
                    format!("{:02}", shown_hour(c, now))
                } else {
                    shown_hour(c, now).to_string()
                },
                format!("{:02}", now.minute),
            ];
            if c.seconds {
                parts.push(format!("{:02}", now.second));
            }
            let (cw, ch) = (30.0 * k, 34.0 * k);
            let gap = 4.0 * k;
            let tt = Type {
                size: 21.0 * k,
                weight: heavy(700),
            };
            let st = Type {
                size: 9.5 * kd,
                weight: lighter(500),
            };
            let under = if date.is_empty() && ampm.is_none() {
                String::new()
            } else {
                match (ampm, date.is_empty()) {
                    (Some(a), false) => format!("{a} · {date}"),
                    (Some(a), true) => a.to_owned(),
                    (None, _) => date.clone(),
                }
            };
            // The cards alone fill the height; with a line of text beside
            // them, that line sits inwards of the cards.
            let cards_w = parts.len() as f32 * cw + (parts.len() as f32 - 1.0) * gap;
            let under_w = pen.wide(&under, st);
            let side = if under.is_empty() {
                0.0
            } else {
                under_w + 8.0 * k
            };
            let width = (PAD * 2.0 + cards_w + side).ceil();
            let top = (HEIGHT - ch) / 2.0;
            let mid = top + ch / 2.0;
            let card = if s.light_taskbar {
                "#ffffff"
            } else {
                "#26262b"
            };
            let seam = if s.light_taskbar {
                "#d8d8de"
            } else {
                "#0e0e11"
            };
            let cards_x = place(width, PAD, cards_w);
            pen.body.push_str(&format!(
                "<defs><clipPath id=\"up\"><rect x=\"-999\" y=\"0\" width=\"9999\" height=\"{mid:.2}\"/></clipPath><clipPath id=\"down\"><rect x=\"-999\" y=\"{mid:.2}\" width=\"9999\" height=\"999\"/></clipPath></defs>"
            ));
            for (i, now_text) in parts.iter().enumerate() {
                let x = cards_x + i as f32 * (cw + gap);
                let cx = x + cw / 2.0;
                let base = mid + tt.size * 0.355;
                let old = flip.and_then(|f| f.from.get(i)).filter(|o| *o != now_text);
                let p = flip.map_or(1.0, |f| f.progress.clamp(0.0, 1.0));
                let rect = |clip: &str, extra: &str| {
                    format!(
                        "<rect x=\"{x:.2}\" y=\"{top:.2}\" width=\"{cw:.2}\" height=\"{ch:.2}\" rx=\"{:.2}\" fill=\"{card}\" clip-path=\"url(#{clip})\" {extra}/>",
                        6.0 * k
                    )
                };
                match old {
                    Some(old) if p < 1.0 => {
                        // Behind: the new top, the old bottom.
                        pen.body.push_str(&rect("up", ""));
                        pen.text_mid(cx, base, now_text, tt, &time_fill, "clip-path=\"url(#up)\"");
                        pen.body.push_str(&rect("down", ""));
                        pen.text_mid(cx, base, old, tt, &time_fill, "clip-path=\"url(#down)\"");
                        // The flap: the old top folding down to the seam,
                        // then the new bottom unfolding from it.
                        let (half, text, squash) = if p < 0.5 {
                            ("up", old, 1.0 - p * 2.0)
                        } else {
                            ("down", now_text, p * 2.0 - 1.0)
                        };
                        let turn = format!(
                            "transform=\"translate(0 {mid:.2}) scale(1 {:.4}) translate(0 {:.2})\"",
                            squash.max(0.02),
                            -mid
                        );
                        pen.body.push_str(&format!("<g {turn}>"));
                        pen.body.push_str(&rect(half, ""));
                        pen.text_mid(
                            cx,
                            base,
                            text,
                            tt,
                            &time_fill,
                            &format!("clip-path=\"url(#{half})\""),
                        );
                        pen.body.push_str("</g>");
                    }
                    _ => {
                        pen.body.push_str(&format!(
                            "<rect x=\"{x:.2}\" y=\"{top:.2}\" width=\"{cw:.2}\" height=\"{ch:.2}\" rx=\"{:.2}\" fill=\"{card}\"/>",
                            6.0 * k
                        ));
                        pen.text_mid(cx, base, now_text, tt, &time_fill, "");
                    }
                }
                pen.body.push_str(&format!(
                    "<rect x=\"{x:.2}\" y=\"{:.2}\" width=\"{cw:.2}\" height=\"1\" fill=\"{seam}\"/>",
                    mid - 0.5
                ));
            }
            if !under.is_empty() {
                let x = place(width, PAD + cards_w + 8.0 * k, under_w);
                pen.text(
                    x,
                    HEIGHT / 2.0 + st.size * 0.36,
                    &under,
                    st,
                    &date_fill,
                    date_dim,
                );
            }
            Face {
                width,
                height: HEIGHT,
                body: pen.body,
            }
        }
    }
}

/// The empty room inside a face on its outer side that may hang off the
/// screen, so the ink (or the plate) itself meets the screen's edge.
pub fn edge_room(c: &Clock) -> f32 {
    if c.plate && c.style != Style::Flip {
        3.0
    } else {
        PAD - 2.0
    }
}

/// The soft plate behind a face `width` wide whose ink is `ink_h` tall, when
/// the clock has one.
fn plate(body: &mut String, c: &Clock, s: &Setting, width: f32, ink_h: f32) {
    if c.plate {
        body.push_str(&plate_rect(c.plate_colour, s.light_taskbar, width, ink_h));
    }
}

/// A soft plate behind a piece `width` wide whose ink is `ink_h` tall, in
/// `colour` (`None`: dark on a dark taskbar, light on a light one).
pub fn plate_rect(colour: Option<[u8; 3]>, light_taskbar: bool, width: f32, ink_h: f32) -> String {
    let (fill, opacity) = match colour {
        Some(colour) => (hex(colour), 0.85),
        None if light_taskbar => ("#ffffff".to_owned(), 0.6),
        None => ("#000000".to_owned(), 0.38),
    };
    let h = (ink_h + 14.0).clamp(24.0, HEIGHT - 6.0);
    format!(
        "<rect x=\"3.00\" y=\"{:.2}\" width=\"{:.2}\" height=\"{h:.2}\" rx=\"8\" fill=\"{fill}\" fill-opacity=\"{opacity}\"/>",
        (HEIGHT - h) / 2.0,
        (width - 6.0).max(1.0)
    )
}

/// The figures on the flip cards for `now`, to compare with the next
/// minute's.
pub fn flip_parts(c: &Clock, now: &Now) -> Vec<String> {
    let mut parts = vec![
        if c.hour24 {
            format!("{:02}", shown_hour(c, now))
        } else {
            shown_hour(c, now).to_string()
        },
        format!("{:02}", now.minute),
    ];
    if c.seconds {
        parts.push(format!("{:02}", now.second));
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(hour: u32, minute: u32) -> Now {
        Now {
            hour,
            minute,
            second: 7,
            weekday: 5,
            day: 5,
            month: 12,
            year: 2026,
            hijri: Some((25, 6, 1448)),
        }
    }

    fn rough(text: &str, t: Type) -> f32 {
        text.chars().count() as f32 * t.size * 0.55
    }

    fn setting(arabic: bool, at_left: bool) -> Setting<'static> {
        Setting {
            arabic,
            at_left,
            light_taskbar: false,
            families: "Segoe UI",
            measure: &rough,
        }
    }

    #[test]
    fn the_time_reads_in_12_or_24_hours_whatever_windows_uses() {
        let mut c = Clock::default();
        assert_eq!(time_text(&c, &at(0, 5)), "12:05");
        assert_eq!(time_text(&c, &at(13, 5)), "1:05");
        assert_eq!(ampm_text(&c, &at(13, 5), false), Some("PM"));
        assert_eq!(ampm_text(&c, &at(9, 5), true), Some("ص"));
        c.hour24 = true;
        assert_eq!(time_text(&c, &at(0, 5)), "00:05");
        assert_eq!(time_text(&c, &at(13, 5)), "13:05");
        assert_eq!(
            ampm_text(&c, &at(13, 5), false),
            None,
            "24 hours has no AM or PM"
        );
        c.seconds = true;
        assert_eq!(time_text(&c, &at(13, 5)), "13:05:07");
        c.hour24 = false;
        c.ampm = false;
        assert_eq!(ampm_text(&c, &at(13, 5), false), None);
    }

    #[test]
    fn the_date_follows_the_calendar_the_form_and_the_language() {
        let mut c = Clock::default();
        let now = at(10, 0);
        assert_eq!(date_text(&c, &now, false), "Saturday 5 December");
        assert_eq!(date_text(&c, &now, true), "السبت 5 ديسمبر");
        c.date = DateForm::Short;
        assert_eq!(date_text(&c, &now, true), "5 ديسمبر");
        c.date = DateForm::Numbers;
        assert_eq!(date_text(&c, &now, true), "5/12/2026");
        c.calendar = Calendar::Hijri;
        assert_eq!(date_text(&c, &now, false), "25/6/1448");
        c.date = DateForm::Long;
        assert_eq!(date_text(&c, &now, true), "السبت 25 جمادى الآخرة");
        // Without the Hijri day the Gregorian one is shown, not nothing.
        let unknown = Now { hijri: None, ..now };
        assert_eq!(date_text(&c, &unknown, false), "Saturday 5 December");
        c.date = DateForm::Hidden;
        assert_eq!(date_text(&c, &now, true), "");
    }

    #[test]
    fn every_style_draws_inside_its_own_width_on_either_side() {
        for style in Style::ALL {
            for at_left in [false, true] {
                for arabic in [false, true] {
                    let c = Clock {
                        style,
                        ..Clock::default()
                    };
                    let f = face(&c, &at(22, 48), &setting(arabic, at_left), None);
                    assert!(f.width > 40.0 && f.width < 400.0, "{style:?} {}", f.width);
                    assert_eq!(f.height, HEIGHT);
                    assert!(
                        f.body.contains("10:48") || f.body.contains(">48<"),
                        "{style:?}"
                    );
                    // Nothing starts left of the face.
                    for piece in f.body.split("x=\"").skip(1) {
                        let x: f32 = piece.split('"').next().unwrap().parse().unwrap();
                        assert!(x >= -999.0 && x <= f.width, "{style:?} x={x}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_width_does_not_change_with_the_minute() {
        for style in Style::ALL {
            let c = Clock {
                style,
                hour24: true,
                ..Clock::default()
            };
            let s = setting(false, false);
            let a = face(&c, &at(11, 11), &s, None).width;
            let b = face(&c, &at(20, 48), &s, None).width;
            assert_eq!(a, b, "{style:?}");
        }
    }

    #[test]
    fn the_big_clock_has_its_bar_on_the_corners_side() {
        let c = Clock::default();
        let right = face(&c, &at(9, 0), &setting(false, false), None);
        let left = face(&c, &at(9, 0), &setting(false, true), None);
        let bar_x = |f: &Face| -> f32 {
            let rect = f.body.split("<rect x=\"").nth(1).unwrap();
            rect.split('"').next().unwrap().parse().unwrap()
        };
        assert!(bar_x(&right) > right.width / 2.0);
        assert!(bar_x(&left) < left.width / 2.0);
        // Moved to the inner side it changes ends; hidden, it is gone and
        // the face is narrower.
        let inner = Clock {
            bar: BarSide::Inner,
            ..Clock::default()
        };
        let f = face(&inner, &at(9, 0), &setting(false, false), None);
        assert!(bar_x(&f) < f.width / 2.0);
        assert_eq!(f.width, right.width);
        let none = Clock {
            bar: BarSide::Hidden,
            ..Clock::default()
        };
        let f = face(&none, &at(9, 0), &setting(false, false), None);
        assert!(!f.body.contains("<rect"));
        assert!(f.width < right.width);
    }

    /// The baselines of the pieces of text in a face, in the order drawn.
    fn baselines(f: &Face) -> Vec<f32> {
        f.body
            .split("<text ")
            .skip(1)
            .map(|t| {
                let y = t.split("y=\"").nth(1).unwrap();
                y.split('"').next().unwrap().parse().unwrap()
            })
            .collect()
    }

    #[test]
    fn the_editor_moves_only_what_it_says() {
        let s = setting(false, false);
        let now = at(9, 0);
        let usual = face(&Clock::default(), &now, &s, None);
        // An older save (none of the new choices) draws as it always did.
        let old: Clock = serde_json::from_str(r#"{"style":"Big","size":1.0}"#).unwrap();
        assert_eq!(face(&old, &now, &s, None), usual);
        // The date's size leaves the time's alone.
        let big_date = Clock {
            date_size: 1.4,
            ..Clock::default()
        };
        let f = face(&big_date, &now, &s, None);
        assert!(f.body.contains("font-size=\"22\"") && f.body.contains("font-size=\"15.4\""));
        // The date above the time.
        let swapped = Clock {
            date_first: true,
            ampm: false,
            ..Clock::default()
        };
        let y = baselines(&face(&swapped, &now, &s, None));
        assert!(y[1] < y[0], "the date's line is above the time's: {y:?}");
        // More room pushes the lines apart, still centred.
        let apart = |spacing: f32| {
            let c = Clock {
                spacing,
                ampm: false,
                ..Clock::default()
            };
            let y = baselines(&face(&c, &now, &s, None));
            y[1] - y[0]
        };
        assert!(apart(12.0) > apart(0.0) + 11.0);
        // A weight is the time's; the date goes lighter with it.
        let heavy = Clock {
            weight: Weight::Heavy,
            ..Clock::default()
        };
        let f = face(&heavy, &now, &s, None);
        assert!(f.body.contains("font-weight=\"900\"") && f.body.contains("font-weight=\"600\""));
        // A plate is drawn first, behind everything.
        let plated = Clock {
            plate: true,
            ..Clock::default()
        };
        let f = face(&plated, &now, &s, None);
        assert!(f.body.starts_with("<rect x=\"3.00\""));
        assert_eq!(f.width, usual.width);
    }

    proptest::proptest! {
        /// Whatever is set, every face stays inside the taskbar's height and
        /// its own width.
        #[test]
        fn any_setting_stays_inside_the_face(
            size in 0.0f32..3.0, date_size in 0.0f32..3.0, spacing in -5.0f32..40.0,
            bar_width in 0.0f32..20.0, date_first: bool, plate: bool, style in 0usize..4,
            bar in 0usize..3, at_left: bool,
        ) {
            let c = Clock {
                style: Style::ALL[style],
                size, date_size, spacing, bar_width, date_first, plate,
                bar: [BarSide::Outer, BarSide::Inner, BarSide::Hidden][bar],
                ..Clock::default()
            };
            let f = face(&c, &at(22, 48), &setting(true, at_left), None);
            for y in baselines(&f) {
                proptest::prop_assert!(y > 4.0 && y <= HEIGHT, "y={y}");
            }
            for piece in f.body.split(" x=\"").skip(1) {
                let x: f32 = piece.split('"').next().unwrap().parse().unwrap();
                proptest::prop_assert!(x >= -999.0 && x <= f.width, "x={x}");
            }
        }
    }

    #[test]
    fn a_flip_shows_the_flap_only_on_the_card_that_changed() {
        let c = Clock {
            style: Style::Flip,
            hour24: true,
            ..Clock::default()
        };
        let s = setting(false, false);
        let still = face(&c, &at(9, 41), &s, None);
        assert!(!still.body.contains("scale("));
        let turning = Flip {
            from: flip_parts(&c, &at(9, 40)),
            progress: 0.25,
        };
        let moving = face(&c, &at(9, 41), &s, Some(&turning));
        assert_eq!(
            moving.body.matches("scale(").count(),
            1,
            "only the minutes turn"
        );
        assert!(moving.body.contains(">40<") && moving.body.contains(">41<"));
        assert_eq!(moving.width, still.width);
        let done = Flip {
            progress: 1.0,
            ..turning
        };
        assert_eq!(face(&c, &at(9, 41), &s, Some(&done)).body, still.body);
    }

    #[test]
    fn words_are_safe_inside_the_drawing() {
        assert_eq!(escape("a<b & \"c\""), "a&lt;b &amp; &quot;c&quot;");
    }
}
