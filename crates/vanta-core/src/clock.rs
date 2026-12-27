//! VANTA's clock (`04` S2): what the user chose for it, and what the time
//! and the date say with those choices. The faces and their options are
//! 0.1.0's clock's (`clock_face.rs`) with the plan's additions
//! (`_dev/research/S2-clock.md`, `_dev/decisions.md`). The words (the
//! days, the months, AM and PM, the date presets) come from the app's
//! locale files through [`Words`], so this part is plain text, tested
//! anywhere.

use serde::{Deserialize, Serialize};

use crate::bar_look::{Glass, Rgb};

/// The clock's faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Face {
    /// A large time, the date under it and a bar of colour beside them
    /// (0.1.0's Big, his picture).
    #[default]
    Large,
    /// The hour and the minute on cards that flip.
    Flip,
    /// Time and date on one line.
    Line,
    /// A large thin time with a small date.
    Thin,
    /// The time over the weekday over the date.
    Stacked,
    /// The time alone.
    Minimal,
    /// A small dial with hands, the date beside it.
    Analog,
}

impl Face {
    pub const ALL: [Face; 7] = [
        Face::Large,
        Face::Flip,
        Face::Line,
        Face::Thin,
        Face::Stacked,
        Face::Minimal,
        Face::Analog,
    ];

    /// Whether the face shows a date at all.
    pub fn has_date(self) -> bool {
        self != Face::Minimal
    }

    /// Whether the face has the bar of colour beside its text.
    pub fn has_bar(self) -> bool {
        matches!(self, Face::Large | Face::Stacked)
    }
}

/// 12 or 24 hours.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Hours {
    /// As the region's time format in Windows' settings.
    #[default]
    Windows,
    H12,
    H24,
}

/// How AM and PM show beside a 12-hour time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AmPm {
    Hidden,
    /// Smaller and lighter than the figures (0.1.0's).
    #[default]
    Small,
    /// As large as the figures (Windows 11's).
    Same,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Calendar {
    #[default]
    Gregorian,
    Hijri,
    /// The Gregorian date, then the Hijri one.
    Both,
}

/// How the date is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DateForm {
    /// "Saturday, 5 December".
    #[default]
    Long,
    /// "5 December".
    Short,
    /// "5/12/2026".
    Numbers,
    /// No date.
    Hidden,
    /// The user's own pattern ([`Clock::pattern`]).
    Custom,
}

/// The typeface.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Font {
    /// The fonts VANTA carries.
    Bundled,
    /// Thmanyah, when it is installed.
    Thmanyah,
    /// An installed family, by name.
    Installed(String),
}

/// 0.1.0's: wide geometric figures, installed with Windows 10 and 11.
pub const DEFAULT_FAMILY: &str = "Bahnschrift";

impl Default for Font {
    fn default() -> Self {
        Font::Installed(DEFAULT_FAMILY.to_owned())
    }
}

/// How heavy the figures are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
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
    pub fn value(self) -> Option<u16> {
        match self {
            Weight::Auto => None,
            Weight::Light => Some(300),
            Weight::Regular => Some(400),
            Weight::Bold => Some(700),
            Weight::Heavy => Some(900),
        }
    }
}

/// Where the date goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    #[default]
    Below,
    Above,
    Beside,
}

/// Where the bar of colour stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BarSide {
    /// On the side of the screen's edge.
    #[default]
    Outer,
    /// On the side of the apps.
    Inner,
    Hidden,
}

/// What lies behind the clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Plate {
    #[default]
    None,
    /// [`Glass::Solid`] or a glass material.
    Glass(Glass),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Digits {
    #[default]
    Latin,
    /// ٠١٢٣٤٥٦٧٨٩.
    ArabicIndic,
}

/// Where the clock stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    /// Among the bar's elements, where the layout puts it.
    #[default]
    Bar,
    /// At a corner of the screen on the bar's edge.
    Corner,
}

/// Which corner, on the bar's edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Corner {
    Left,
    #[default]
    Right,
}

/// The ranges the clock's numbers keep to (0.1.0's, `_dev/decisions.md`).
pub mod range {
    use std::ops::RangeInclusive;

    /// The time's size, % of the face's own.
    pub const SIZE: RangeInclusive<u8> = 80..=130;
    /// The date's size, % of the face's own.
    pub const DATE_SIZE: RangeInclusive<u8> = 70..=140;
    /// Between the time and the date, tenths of a DIP.
    pub const SPACING: RangeInclusive<u8> = 0..=120;
    /// The bar of colour's thickness, DIP.
    pub const BAR_WIDTH: RangeInclusive<u8> = 2..=6;
    /// Its length, % of the text's height.
    pub const BAR_LENGTH: RangeInclusive<u8> = 50..=100;
    /// Its ends' rounding, % of half its thickness.
    pub const BAR_RADIUS: RangeInclusive<u8> = 0..=100;
    /// Room inside the plate round the clock, DIP.
    pub const PLATE_PADDING: RangeInclusive<u8> = 0..=12;
    /// The plate's corners, DIP.
    pub const PLATE_RADIUS: RangeInclusive<u8> = 0..=16;
}

/// The clock as the user set it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    /// The VANTA bar shows it.
    pub on: bool,
    pub face: Face,
    pub hours: Hours,
    pub seconds: bool,
    pub ampm: AmPm,
    pub calendar: Calendar,
    pub date: DateForm,
    /// [`DateForm::Custom`]'s pattern, in Windows' date letters.
    pub pattern: String,
    pub font: Font,
    pub weight: Weight,
    /// The time's size, % ([`range::SIZE`]).
    pub size: u8,
    /// The date's size, % ([`range::DATE_SIZE`]).
    pub date_size: u8,
    /// Between the time and the date, tenths of a DIP.
    pub spacing: u8,
    pub order: Order,
    /// `None`: the bar's text colour.
    pub time_colour: Option<Rgb>,
    /// `None`: the bar's text colour, dimmed.
    pub date_colour: Option<Rgb>,
    /// The bar of colour's, the line's dot, the dial's centre; `None`:
    /// the app's accent.
    pub accent: Option<Rgb>,
    pub bar: BarSide,
    pub bar_width: u8,
    pub bar_length: u8,
    pub bar_radius: u8,
    pub plate: Plate,
    /// A solid plate's colour; `None`: dark on a dark bar, light on a
    /// light one.
    pub plate_colour: Option<Rgb>,
    pub plate_padding: u8,
    pub plate_radius: u8,
    pub digits: Digits,
    pub place: Place,
    pub corner: Corner,
    /// Without the VANTA bar: over Windows' taskbar, while Windows' own
    /// clock is switched off.
    pub free: bool,
}

/// [`DateForm::Custom`]'s pattern until one is written: the long date
/// with its year.
pub const DEFAULT_PATTERN: &str = "dddd d MMMM yyyy";

/// The room between the time and the date as 0.1.0 drew its faces,
/// tenths of a DIP.
pub const SPACING: u8 = 65;

impl Default for Clock {
    fn default() -> Self {
        Clock {
            on: true,
            face: Face::Large,
            hours: Hours::Windows,
            seconds: false,
            ampm: AmPm::Small,
            calendar: Calendar::Gregorian,
            date: DateForm::Long,
            pattern: DEFAULT_PATTERN.to_owned(),
            font: Font::default(),
            weight: Weight::Auto,
            size: 100,
            date_size: 100,
            spacing: SPACING,
            order: Order::Below,
            time_colour: None,
            date_colour: None,
            accent: None,
            bar: BarSide::Outer,
            bar_width: 3,
            bar_length: 100,
            bar_radius: 100,
            plate: Plate::None,
            plate_colour: None,
            plate_padding: 7,
            plate_radius: 8,
            digits: Digits::Latin,
            place: Place::Bar,
            corner: Corner::Right,
            free: false,
        }
    }
}

impl Clock {
    /// The same, every number within its range.
    pub fn clamped(&self) -> Clock {
        let keep = |v: u8, r: std::ops::RangeInclusive<u8>| v.clamp(*r.start(), *r.end());
        Clock {
            size: keep(self.size, range::SIZE),
            date_size: keep(self.date_size, range::DATE_SIZE),
            spacing: keep(self.spacing, range::SPACING),
            bar_width: keep(self.bar_width, range::BAR_WIDTH),
            bar_length: keep(self.bar_length, range::BAR_LENGTH),
            bar_radius: keep(self.bar_radius, range::BAR_RADIUS),
            plate_padding: keep(self.plate_padding, range::PLATE_PADDING),
            plate_radius: keep(self.plate_radius, range::PLATE_RADIUS),
            ..self.clone()
        }
    }

    /// Whether the time shows 24 hours, `windows` being the region's
    /// choice.
    pub fn hour24(&self, windows: bool) -> bool {
        match self.hours {
            Hours::Windows => windows,
            Hours::H12 => false,
            Hours::H24 => true,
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

/// The words the clock writes, in the UI's language.
#[derive(Debug, Clone, Copy)]
pub struct Words<'a> {
    /// Monday first.
    pub weekdays: [&'a str; 7],
    pub months: [&'a str; 12],
    pub hijri_months: [&'a str; 12],
    pub am: &'a str,
    pub pm: &'a str,
    /// The three date presets' patterns: Long, Short, Numbers.
    pub presets: [&'a str; 3],
    /// Whether a short name is the full one's first three letters
    /// (English); otherwise it is the full name (Arabic has none).
    pub short_names: bool,
}

/// The hour as shown: 0–23, or 1–12.
pub fn shown_hour(now: &Now, h24: bool) -> u32 {
    if h24 {
        now.hour
    } else {
        match now.hour % 12 {
            0 => 12,
            h => h,
        }
    }
}

/// The time's figures: "9:05", "21:05", "09:05", "9:05:30" (0.1.0's).
pub fn time_text(c: &Clock, now: &Now, h24: bool) -> String {
    let parts = time_parts(c, now, h24);
    parts.join(":")
}

/// The figures of each part of the time: the hour (two figures in 24
/// hours), the minute, the second when shown. The flip cards show these.
pub fn time_parts(c: &Clock, now: &Now, h24: bool) -> Vec<String> {
    let h = shown_hour(now, h24);
    let mut parts = vec![
        if h24 {
            format!("{h:02}")
        } else {
            h.to_string()
        },
        format!("{:02}", now.minute),
    ];
    if c.seconds {
        parts.push(format!("{:02}", now.second));
    }
    parts
}

/// The widest the time can be: every figure the widest one.
pub fn widest_time(c: &Clock, h24: bool) -> &'static str {
    match (h24, c.seconds) {
        (true, false) => "00:00",
        (true, true) => "00:00:00",
        (false, false) => "10:00",
        (false, true) => "10:00:00",
    }
}

/// AM or PM in the UI's language, when the clock shows them.
pub fn ampm_text<'a>(c: &Clock, now: &Now, h24: bool, w: &Words<'a>) -> Option<&'a str> {
    (!h24 && c.ampm != AmPm::Hidden).then_some(if now.hour < 12 { w.am } else { w.pm })
}

/// The pattern the date is written in; `None` when it is hidden.
pub fn pattern<'a>(c: &'a Clock, w: &Words<'a>) -> Option<&'a str> {
    match c.date {
        DateForm::Long => Some(w.presets[0]),
        DateForm::Short => Some(w.presets[1]),
        DateForm::Numbers => Some(w.presets[2]),
        DateForm::Hidden => None,
        DateForm::Custom => Some(c.pattern.as_str()),
    }
}

/// A piece of a date pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// `d` repeated 1 to 4 times, `M` likewise, `y` 2 or 4 times.
    Day(usize),
    Month(usize),
    Year(usize),
    Text(String),
}

/// `pattern` in pieces: runs of `d`, `M` and `y` (Windows' date letters),
/// text in single quotes as it is (two quotes: one), anything else as it
/// is.
fn pieces(pattern: &str) -> Vec<Piece> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out: Vec<Piece> = Vec::new();
    let mut text = String::new();
    let mut i = 0;
    let flush = |text: &mut String, out: &mut Vec<Piece>| {
        if !text.is_empty() {
            out.push(Piece::Text(std::mem::take(text)));
        }
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                if chars.get(i + 1) == Some(&'\'') {
                    text.push('\'');
                    i += 2;
                    continue;
                }
                i += 1;
                while i < chars.len() {
                    if chars[i] == '\'' {
                        if chars.get(i + 1) == Some(&'\'') {
                            text.push('\'');
                            i += 2;
                            continue;
                        }
                        break;
                    }
                    text.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            'd' | 'M' | 'y' => {
                let mut n = 1;
                while chars.get(i + n) == Some(&c) {
                    n += 1;
                }
                flush(&mut text, &mut out);
                out.push(match c {
                    'd' => Piece::Day(n.min(4)),
                    'M' => Piece::Month(n.min(4)),
                    _ => Piece::Year(if n <= 2 { 2 } else { 4 }),
                });
                i += n;
            }
            _ => {
                text.push(c);
                i += 1;
            }
        }
    }
    flush(&mut text, &mut out);
    out
}

/// A name, short: the first three letters where the language shortens
/// names so.
fn short(name: &str, w: &Words) -> String {
    if w.short_names {
        name.chars().take(3).collect()
    } else {
        name.to_owned()
    }
}

/// `pattern` written for a day: `months` its calendar's month names.
fn written(
    pattern: &str,
    (day, month, year): (u32, u32, i32),
    weekday: u32,
    months: &[&str; 12],
    w: &Words,
) -> String {
    let month_name = months[(month.clamp(1, 12) - 1) as usize];
    let weekday_name = w.weekdays[(weekday % 7) as usize];
    let mut out = String::new();
    for piece in pieces(pattern) {
        match piece {
            Piece::Day(1) => out.push_str(&day.to_string()),
            Piece::Day(2) => out.push_str(&format!("{day:02}")),
            Piece::Day(3) => out.push_str(&short(weekday_name, w)),
            Piece::Day(_) => out.push_str(weekday_name),
            Piece::Month(1) => out.push_str(&month.to_string()),
            Piece::Month(2) => out.push_str(&format!("{month:02}")),
            Piece::Month(3) => out.push_str(&short(month_name, w)),
            Piece::Month(_) => out.push_str(month_name),
            Piece::Year(2) => out.push_str(&format!("{:02}", year.rem_euclid(100))),
            Piece::Year(_) => out.push_str(&year.to_string()),
            Piece::Text(t) => out.push_str(&t),
        }
    }
    out.trim().to_owned()
}

/// `pattern` without its weekday (`ddd`, `dddd`) and the text joining it
/// to the rest.
pub fn without_weekday(pattern: &str) -> String {
    let list = pieces(pattern);
    let weekday = |p: &Piece| matches!(p, Piece::Day(n) if *n >= 3);
    let Some(at) = list.iter().position(weekday) else {
        return pattern.to_owned();
    };
    let mut kept: Vec<Piece> = Vec::new();
    for (i, p) in list.iter().enumerate() {
        if weekday(p) {
            continue;
        }
        // The text right after the weekday (or right before it when it is
        // last) joins it to the rest.
        let joins =
            matches!(p, Piece::Text(_)) && (i == at + 1 || (i + 1 == at && at + 1 == list.len()));
        if !joins {
            kept.push(p.clone());
        }
    }
    let mut out = String::new();
    for p in kept {
        match p {
            Piece::Day(n) => out.push_str(&"d".repeat(n)),
            Piece::Month(n) => out.push_str(&"M".repeat(n)),
            Piece::Year(n) => out.push_str(&"y".repeat(n)),
            // Quoted only where it holds a date letter or a quote.
            Piece::Text(t) if t.contains(['d', 'M', 'y', '\'']) => {
                out.push('\'');
                out.push_str(&t.replace('\'', "''"));
                out.push('\'');
            }
            Piece::Text(t) => out.push_str(&t),
        }
    }
    out
}

/// The separator between the Gregorian date and the Hijri one.
pub const BOTH: &str = " · ";

/// The date as `pattern` writes it in the chosen calendar.
pub fn date_with(c: &Clock, now: &Now, pattern: &str, w: &Words) -> String {
    let gregorian = || {
        written(
            pattern,
            (now.day, now.month, now.year),
            now.weekday,
            &w.months,
            w,
        )
    };
    match (c.calendar, now.hijri) {
        (Calendar::Gregorian, _) | (_, None) => gregorian(),
        (Calendar::Hijri, Some(h)) => written(pattern, h, now.weekday, &w.hijri_months, w),
        (Calendar::Both, Some(h)) => {
            let hijri = written(
                &without_weekday(pattern),
                h,
                now.weekday,
                &w.hijri_months,
                w,
            );
            let g = gregorian();
            if hijri.is_empty() {
                g
            } else {
                format!("{g}{BOTH}{hijri}")
            }
        }
    }
}

/// The date as the options ask; empty when it is hidden or the face shows
/// none.
pub fn date_text(c: &Clock, now: &Now, w: &Words) -> String {
    match pattern(c, w) {
        Some(p) if c.face.has_date() => date_with(c, now, p, w),
        _ => String::new(),
    }
}

/// The Stacked face's middle line: the weekday, when there is a date.
pub fn weekday_text<'a>(c: &Clock, now: &Now, w: &Words<'a>) -> &'a str {
    if pattern(c, w).is_some() {
        w.weekdays[(now.weekday % 7) as usize]
    } else {
        ""
    }
}

/// The Stacked face's last line: the date without its weekday.
pub fn date_without_weekday(c: &Clock, now: &Now, w: &Words) -> String {
    match pattern(c, w) {
        Some(p) => date_with(c, now, &without_weekday(p), w),
        None => String::new(),
    }
}

/// Day, month and year out of "25/6/1448", whatever digits it is written
/// in and whatever marks are between; `None` when it is not a Hijri date
/// (0.1.0's).
pub fn parse_hijri(text: &str) -> Option<(u32, u32, i32)> {
    let plain: String = text
        .chars()
        .filter_map(|c| match c {
            '/' => Some('/'),
            c => c
                .to_digit(10)
                .or_else(|| {
                    ('\u{0660}'..='\u{0669}')
                        .contains(&c)
                        .then(|| c as u32 - 0x0660)
                })
                .and_then(|d| char::from_digit(d, 10)),
        })
        .collect();
    let mut parts = plain.split('/');
    let day: u32 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let year: i32 = parts.next()?.parse().ok()?;
    ((1..=30).contains(&day) && (1..=12).contains(&month) && (1300..1700).contains(&year))
        .then_some((day, month, year))
}

/// How long from `second` and `millis` into the minute until the clock
/// next changes: the next second when it shows seconds, the next minute
/// otherwise.
pub fn until_next(second: u32, millis: u32, seconds: bool) -> std::time::Duration {
    let millis = millis.min(999);
    let into = if seconds {
        millis
    } else {
        second.min(59) * 1000 + millis
    };
    let period = if seconds { 1000 } else { 60_000 };
    std::time::Duration::from_millis(u64::from(period - into))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Words<'static> {
        Words {
            weekdays: [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ],
            months: [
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
            ],
            hijri_months: [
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
            ],
            am: "AM",
            pm: "PM",
            presets: ["dddd, d MMMM", "d MMMM", "d/M/yyyy"],
            short_names: true,
        }
    }

    fn arabic() -> Words<'static> {
        Words {
            weekdays: [
                "الاثنين",
                "الثلاثاء",
                "الأربعاء",
                "الخميس",
                "الجمعة",
                "السبت",
                "الأحد",
            ],
            months: [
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
            ],
            hijri_months: [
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
            ],
            am: "ص",
            pm: "م",
            presets: ["dddd . d MMMM", "d MMMM", "d/M/yyyy"],
            short_names: false,
        }
    }

    /// Saturday 5 December 2026, 17:23:09; 25 Jumada II 1448.
    fn now() -> Now {
        Now {
            hour: 17,
            minute: 23,
            second: 9,
            weekday: 5,
            day: 5,
            month: 12,
            year: 2026,
            hijri: Some((25, 6, 1448)),
        }
    }

    #[test]
    fn the_time_reads_as_0_1_0s_in_12_or_24_hours() {
        let mut c = Clock::default();
        let n = now();
        assert_eq!(time_text(&c, &n, true), "17:23");
        assert_eq!(time_text(&c, &n, false), "5:23");
        c.seconds = true;
        assert_eq!(time_text(&c, &n, false), "5:23:09");
        let early = Now {
            hour: 0,
            minute: 5,
            ..n
        };
        assert_eq!(time_text(&Clock::default(), &early, false), "12:05");
        assert_eq!(time_text(&Clock::default(), &early, true), "00:05");
        assert_eq!(time_parts(&c, &early, true), ["00", "05", "09"]);
    }

    #[test]
    fn twelve_or_twenty_four_hours_follow_windows_unless_chosen() {
        let mut c = Clock::default();
        assert!(c.hour24(true));
        assert!(!c.hour24(false));
        c.hours = Hours::H12;
        assert!(!c.hour24(true));
        c.hours = Hours::H24;
        assert!(c.hour24(false));
    }

    #[test]
    fn am_and_pm_show_only_beside_twelve_hours() {
        let c = Clock::default();
        let w = words();
        assert_eq!(ampm_text(&c, &now(), false, &w), Some("PM"));
        let morning = Now { hour: 9, ..now() };
        assert_eq!(ampm_text(&c, &morning, false, &arabic()), Some("ص"));
        assert_eq!(ampm_text(&c, &now(), true, &w), None);
        let hidden = Clock {
            ampm: AmPm::Hidden,
            ..c
        };
        assert_eq!(ampm_text(&hidden, &now(), false, &w), None);
    }

    #[test]
    fn the_presets_write_the_date_as_his_picture_in_arabic() {
        let c = Clock::default();
        assert_eq!(date_text(&c, &now(), &words()), "Saturday, 5 December");
        assert_eq!(date_text(&c, &now(), &arabic()), "السبت . 5 ديسمبر");
        let short = Clock {
            date: DateForm::Short,
            ..c.clone()
        };
        assert_eq!(date_text(&short, &now(), &words()), "5 December");
        let numbers = Clock {
            date: DateForm::Numbers,
            ..c.clone()
        };
        assert_eq!(date_text(&numbers, &now(), &words()), "5/12/2026");
        let hidden = Clock {
            date: DateForm::Hidden,
            ..c.clone()
        };
        assert_eq!(date_text(&hidden, &now(), &words()), "");
        let minimal = Clock {
            face: Face::Minimal,
            ..c
        };
        assert_eq!(date_text(&minimal, &now(), &words()), "");
    }

    #[test]
    fn a_custom_pattern_takes_windows_date_letters_and_quoted_text() {
        let w = words();
        let custom = |p: &str| {
            let c = Clock {
                date: DateForm::Custom,
                pattern: p.to_owned(),
                ..Clock::default()
            };
            date_text(&c, &now(), &w)
        };
        assert_eq!(custom("ddd d MMM yy"), "Sat 5 Dec 26");
        assert_eq!(custom("dd/MM/yyyy"), "05/12/2026");
        assert_eq!(custom("'Day' d 'of' MMMM"), "Day 5 of December");
        assert_eq!(custom("d 'o''clock'"), "5 o'clock");
        assert_eq!(custom("yyyyy-M"), "2026-12");
        // Arabic has no short names: the full one.
        let c = Clock {
            date: DateForm::Custom,
            pattern: "ddd d MMM".to_owned(),
            ..Clock::default()
        };
        assert_eq!(date_text(&c, &now(), &arabic()), "السبت 5 ديسمبر");
    }

    #[test]
    fn the_hijri_date_and_both_calendars_together() {
        let w = words();
        let hijri = Clock {
            calendar: Calendar::Hijri,
            ..Clock::default()
        };
        assert_eq!(date_text(&hijri, &now(), &w), "Saturday, 25 Jumada II");
        let both = Clock {
            calendar: Calendar::Both,
            ..Clock::default()
        };
        assert_eq!(
            date_text(&both, &now(), &w),
            "Saturday, 5 December · 25 Jumada II"
        );
        assert_eq!(
            date_text(&both, &now(), &arabic()),
            "السبت . 5 ديسمبر · 25 جمادى الآخرة"
        );
        // Unknown Hijri date: the Gregorian one alone.
        let unknown = Now {
            hijri: None,
            ..now()
        };
        assert_eq!(date_text(&both, &unknown, &w), "Saturday, 5 December");
    }

    #[test]
    fn the_weekday_leaves_a_pattern_with_what_joins_it() {
        assert_eq!(without_weekday("dddd, d MMMM"), "d MMMM");
        assert_eq!(without_weekday("dddd . d MMMM"), "d MMMM");
        assert_eq!(without_weekday("d MMMM, dddd"), "d MMMM");
        assert_eq!(without_weekday("d/M/yyyy"), "d/M/yyyy");
        assert_eq!(without_weekday("'on' dddd d MMMM"), "on d MMMM");
        assert_eq!(without_weekday("'Day' dddd d"), "'Day 'd");
        let c = Clock {
            face: Face::Stacked,
            ..Clock::default()
        };
        assert_eq!(weekday_text(&c, &now(), &words()), "Saturday");
        assert_eq!(date_without_weekday(&c, &now(), &words()), "5 December");
    }

    #[test]
    fn a_hijri_date_is_read_in_either_digits() {
        assert_eq!(parse_hijri("25/6/1448"), Some((25, 6, 1448)));
        assert_eq!(parse_hijri("٢٥/٦/١٤٤٨"), Some((25, 6, 1448)));
        assert_eq!(
            parse_hijri("\u{200f}25/\u{200f}6/\u{200f}1448"),
            Some((25, 6, 1448))
        );
        assert_eq!(parse_hijri("5/12/2026"), None);
        assert_eq!(parse_hijri("nonsense"), None);
    }

    #[test]
    fn the_next_tick_is_on_the_minute_or_the_second() {
        use std::time::Duration;
        assert_eq!(until_next(0, 0, false), Duration::from_secs(60));
        assert_eq!(until_next(59, 999, false), Duration::from_millis(1));
        assert_eq!(until_next(30, 250, false), Duration::from_millis(29_750));
        assert_eq!(until_next(30, 250, true), Duration::from_millis(750));
        assert_eq!(until_next(30, 0, true), Duration::from_secs(1));
    }

    #[test]
    fn numbers_keep_to_their_ranges_and_old_settings_read() {
        let c = Clock {
            size: 200,
            bar_width: 0,
            spacing: 255,
            ..Clock::default()
        }
        .clamped();
        assert_eq!((c.size, c.bar_width, c.spacing), (130, 2, 120));
        let read: Clock =
            serde_json::from_str(r#"{"face":"flip","plate":{"glass":"frosted"}}"#).expect("reads");
        assert_eq!(read.face, Face::Flip);
        assert_eq!(read.plate, Plate::Glass(Glass::Frosted));
        assert_eq!(read.font, Font::Installed("Bahnschrift".to_owned()));
        let back: Clock =
            serde_json::from_str(&serde_json::to_string(&read).expect("writes")).expect("reads");
        assert_eq!(back, read);
    }
}
