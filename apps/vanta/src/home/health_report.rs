//! The health report (`07` P7: "export a one-page health report (PNG/PDF)
//! and JSON"): what the page's cards have read, saved where the person
//! chooses.
//!
//! The page ([`Sheet`]) says what the cards say, in the UI's language, font
//! and direction, on one A4 page in the light colours ([`draw`]): the
//! score, what takes points off it, and each card's figures. What does not
//! fit at full size is drawn smaller, never on a second page. The picture
//! is that page; the PDF holds the same picture ([`pdf`], no library: one
//! page, one image, as PDF 1.4 has them). The JSON ([`json`]) has the
//! figures themselves, in English and in plain units, for another program.
//!
//! Neither names the person or the computer: no device's own name (a
//! headset's often has its owner's), no network, no serial number, and the
//! programs' names without the person's in them
//! ([`crate::report::Personal`]).
//!
//! `#![allow(unsafe_code)]`: Direct2D draws the page into a WIC bitmap.
#![allow(unsafe_code)]

use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Datelike, Local, Timelike};
use serde_json::{json, Value};
use vanta_health::drivers::{self, Driver, Kind};
use vanta_health::drives::{Bus, Drive, Verdict};
use vanta_health::integrity::{DriveError, Restart};
use vanta_health::score::{Factor, Score, Standing};
use vanta_ui::layout::{Direction, Size};
use vanta_ui::surface::d2d;
use vanta_ui::text::{Digits, Para, Style, Text, TextAlign, TextLayout, UiFont};
use vanta_ui::tokens::{
    chart, sidebar, soft, space, status, Color, Theme, BG_RAISED, DANGER, LINE_STRONG, LINE_SUBTLE,
    OK, TEXT_PRIMARY, TEXT_SECONDARY, WARN,
};
use vanta_ui::widgets::status::Tone;
use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
    D2D1_PIXEL_FORMAT, D2D_SIZE_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1DeviceContext, ID2D1Factory, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
    D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_ELLIPSE,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_FEATURE_LEVEL_DEFAULT, D2D1_LINE_JOIN_ROUND,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_RENDER_TARGET_USAGE_NONE,
    D2D1_STROKE_STYLE_PROPERTIES, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
    WICBitmapCacheOnLoad,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows_numerics::{Matrix3x2, Vector2};

use super::health_score::Read;
use crate::file_dialog::{self, Owner};
use crate::i18n::{is_arabic, tr, trf, trn};
use crate::report::Personal;

/// An A4 page at 96 DPI, and how many pixels each of its DIPs is drawn
/// with (240 DPI: a page printed from it is sharp).
const PAPER: Size = Size::new(794.0, 1123.0);
const PIXELS: f32 = 2.5;
/// The page's edge to what is on it.
const MARGIN: f32 = space::SCALE[9];
/// How small the page is drawn at the least when it holds much.
const SIZES: [f32; 6] = [1.0, 0.92, 0.84, 0.76, 0.68, 0.6];
/// The drives and the factors named, at most.
const DRIVES: usize = 6;
const FACTORS: usize = 8;

/// A line of the page: what it is, its figure, what is said under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub name: String,
    pub value: String,
    pub caption: String,
    pub tone: Tone,
}

impl Line {
    fn new(name: impl Into<String>, value: impl Into<String>, caption: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
            caption: caption.into(),
            tone: Tone::Neutral,
        }
    }

    fn toned(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub title: String,
    pub lines: Vec<Line>,
}

/// What the page says.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub title: String,
    pub when: String,
    pub made_by: String,
    pub score: u32,
    pub tone: Tone,
    pub standing: String,
    pub sentence: String,
    /// What takes points off, and how many.
    pub factors: Vec<(String, String)>,
    /// The page's two columns, the start one first.
    pub columns: [Vec<Section>; 2],
}

fn join(parts: &[String]) -> String {
    parts.join(super::health::separator(is_arabic()))
}

/// `t` in words, with its year, for another day's reader: "22 December
/// 2026, 20:41", the time as Windows' clock writes it.
fn words_of(t: DateTime<Local>) -> String {
    let day = vanta_health::battery::Day {
        year: u16::try_from(t.year()).unwrap_or(0),
        month: u8::try_from(t.month()).unwrap_or(1),
        day: u8::try_from(t.day()).unwrap_or(1),
    };
    let comma = if is_arabic() { "،" } else { "," };
    format!(
        "{}{comma} {}",
        super::health_battery::day_month(day, 0),
        super::alerts::time_name(t.hour(), t.minute())
    )
}

/// A caption with each of its sentences on a line of its own.
fn sentences(caption: &str) -> String {
    caption.replace(". ", ".\n")
}

/// The same of seconds since 1970, for the integrity card's sentences;
/// kept on one line of theirs.
fn dated(at: i64) -> String {
    DateTime::from_timestamp(at, 0)
        .map(|t| words_of(t.with_timezone(&Local)).replace(' ', "\u{A0}"))
        .unwrap_or_default()
}

fn drive(d: &Drive) -> Line {
    // What it is and how it is, the space on it, and why it is not
    // judged Good: a line each.
    let mut said = super::health::kind_and_size(d);
    let health = d.health.as_ref();
    if let Some(life) = health.and_then(|h| h.life) {
        said.push(format!("{}: {}", tr("Life left"), trf("{}%", &[&life])));
    }
    if let Some(c) = health.and_then(|h| h.celsius) {
        said.push(trf("{}°C", &[&c]));
    }
    let why: Vec<String> = health
        .into_iter()
        .flat_map(|h| &h.reasons)
        .map(|r| super::health::reason(*r))
        .collect();
    let caption = [
        join(&said),
        join(&super::health::space_free(d)),
        why.join(" "),
    ];
    let caption: Vec<String> = caption.into_iter().filter(|l| !l.is_empty()).collect();
    let caption = caption.join("\n");
    let name = super::health_integrity::own_direction(&d.model, is_arabic());
    match health.and_then(|h| h.verdict) {
        Some(v) => {
            let (words, tone) = super::health::verdict(v);
            Line::new(name, tr(words), caption).toned(tone)
        }
        None => Line::new(name, tr("Unknown"), caption),
    }
}

/// The page: what `read` has, with its `score`, as of `when`.
pub fn sheet(read: &Read, score: &Score, when: DateTime<Local>, personal: &Personal) -> Sheet {
    let section = |title: &'static str, lines: Vec<Line>| Section {
        title: tr(title).to_owned(),
        lines,
    };

    let mut drives: Vec<Line> = read.drives.iter().take(DRIVES).map(drive).collect();
    if read.drives.len() > DRIVES {
        let more = read.drives.len() - DRIVES;
        drives.push(Line::new(
            trn("And {} more.", more as u64, &[&more]),
            "",
            "",
        ));
    }
    let memory = read.memory.map(|u| {
        let bytes = super::overview::size;
        Line::new(
            tr("In use"),
            trf("{}%", &[&u.load()]),
            trf(
                "{} of {} in use; {} available.",
                &[&bytes(u.in_use()), &bytes(u.total), &bytes(u.available)],
            ),
        )
    });
    let mut battery = Vec::new();
    for b in &read.batteries {
        if let Some((kept, _)) = super::health_battery::kept_and_worn(b) {
            battery.push(Line::new(
                tr("Capacity"),
                trf("{}%", &[&format!("{kept:.1}")]),
                super::health_battery::capacity_caption(b),
            ));
        }
        if let Some(cycles) = b.cycles {
            battery.push(Line::new(tr("Charge cycles"), cycles.to_string(), ""));
        }
    }
    let heat = read
        .heat
        .now()
        .into_iter()
        .map(|(part, latest, highest)| {
            Line::new(
                part.title(),
                super::health_heat::degrees(latest),
                trf("Highest: {}", &[&super::health_heat::degrees(highest)]),
            )
        })
        .collect();

    let i = &read.integrity;
    let mut windows = Vec::new();
    if let Some(b) = &i.build {
        windows.push(Line::new(
            super::health_integrity::edition(b.windows_11(), &b.edition),
            "",
            trf(
                "Version {} · OS build {}.{}",
                &[&b.version, &b.build, &b.revision],
            ),
        ));
    }
    if let Some(u) = &i.updates {
        let (value, caption) = super::health_integrity::updates(u, dated);
        windows.push(Line::new(tr("Updates"), value, caption));
    }
    let (value, caption) = super::health_integrity::restart(&i.restart);
    windows.push(Line::new(tr("Restart"), value, caption));
    let mut errors = Vec::new();
    if let Some(e) = &i.errors {
        let (value, caption) = super::health_integrity::drive_errors(e, dated);
        errors.push(Line::new(tr("Drive errors"), value, sentences(&caption)));
        let (value, caption) = super::health_integrity::hardware_errors(e, dated);
        errors.push(Line::new(tr("Hardware errors"), value, sentences(&caption)));
    }
    if let Some(d) = &i.devices {
        // How many and what is wrong, never which: a device's name can be
        // a person's.
        let mut codes: Vec<u32> = d.iter().map(|p| p.code).collect();
        codes.sort_unstable();
        codes.dedup();
        let codes: Vec<String> = codes.iter().map(u32::to_string).collect();
        let comma = if is_arabic() { "، " } else { ", " };
        windows.push(Line::new(
            tr("Devices with a problem"),
            if d.is_empty() {
                tr("None").to_owned()
            } else {
                d.len().to_string()
            },
            if d.is_empty() {
                String::new()
            } else {
                trf("Device Manager's code: {}", &[&codes.join(comma)])
            },
        ));
    }
    let slow: Vec<String> = read
        .startup
        .slow
        .iter()
        .map(|n| personal.redact(n))
        .collect();
    let startup = Line::new(
        tr("Start with Windows now"),
        trf("{} of {}", &[&read.startup.on, &read.startup.all]),
        if slow.is_empty() {
            String::new()
        } else {
            let comma = if is_arabic() { "، " } else { ", " };
            trf("High impact: {}", &[&slow.join(comma)])
        },
    );
    let graphics = read
        .drivers
        .iter()
        .filter(|d| d.kind == Kind::Graphics)
        .map(|d| {
            let (value, caption) = super::health_drivers::words(d);
            Line::new(
                super::health_integrity::own_direction(&d.device, is_arabic()),
                value,
                caption,
            )
        })
        .collect();

    let mut factors: Vec<(String, String)> = score
        .factors
        .iter()
        .take(FACTORS)
        .map(|f| {
            let points = f.points();
            (
                super::health_score::words(f),
                trn("{} points", u64::from(points), &[&points]),
            )
        })
        .collect();
    if score.factors.len() > FACTORS {
        let more = score.factors.len() - FACTORS;
        factors.push((trn("And {} more.", more as u64, &[&more]), String::new()));
    }
    let (standing, tone) = super::health_score::standing(score.standing());
    let full = |sections: Vec<Section>| -> Vec<Section> {
        sections
            .into_iter()
            .filter(|s| !s.lines.is_empty())
            .collect()
    };
    Sheet {
        title: tr("Health report").to_owned(),
        when: words_of(when),
        made_by: concat!("VANTA ", env!("CARGO_PKG_VERSION")).to_owned(),
        score: score.score,
        tone,
        standing: tr(standing).to_owned(),
        sentence: match score.factors.len() {
            0 => tr("Nothing here needs you.").to_owned(),
            n => trn("{} things take points off.", n as u64, &[&n]),
        },
        factors,
        columns: [
            full(vec![
                section("Drives", drives),
                section("Memory", memory.into_iter().collect()),
                section("Battery", battery),
                section("Temperatures & fans", heat),
            ]),
            full(vec![
                section("Windows", windows),
                section("Errors in the last 30 days", errors),
                section("Startup", vec![startup]),
                section("The graphics card's driver", graphics),
            ]),
        ],
    }
}

/// The figures, for another program: English, plain units, times in UTC.
pub fn json(read: &Read, score: &Score, when: DateTime<Local>, personal: &Personal) -> Value {
    let utc = |at: i64| {
        DateTime::from_timestamp(at, 0)
            .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    };
    let drives: Vec<Value> = read
        .drives
        .iter()
        .map(|d| {
            let h = d.health.clone().unwrap_or_default();
            json!({
                "model": d.model,
                "bus": match d.bus {
                    Bus::Nvme => "nvme",
                    Bus::Sata => "sata",
                    Bus::Usb => "usb",
                    Bus::Other => "other",
                },
                "solid_state": d.solid,
                "size_bytes": d.size,
                "volumes": d.volumes.iter().map(|v| json!({
                    "letter": v.letter.to_string(),
                    "size_bytes": v.total,
                    "free_bytes": v.free,
                })).collect::<Vec<_>>(),
                "verdict": h.verdict.map(|v| match v {
                    Verdict::Good => "good",
                    Verdict::Watch => "watch",
                    Verdict::ReplaceSoon => "replace_soon",
                }),
                "life_left_percent": h.life,
                "temperature_celsius": h.celsius,
                "hours_powered_on": h.hours,
                "written_bytes": h.written,
                "unsafe_shutdowns": h.unsafe_shutdowns,
                "read_errors": h.media_errors,
                "sectors_replaced": h.reallocated,
                "sectors_waiting": h.pending,
            })
        })
        .collect();
    let batteries: Vec<Value> = read
        .batteries
        .iter()
        .map(|b| {
            json!({
                "unit": if b.in_mwh { "mWh" } else { "relative" },
                "design_capacity": b.design,
                "full_capacity": b.full,
                "worn_percent": super::health_battery::kept_and_worn(b).map(|(_, w)| w),
                "charge_cycles": b.cycles,
            })
        })
        .collect();
    let i = &read.integrity;
    let errors = i.errors.as_ref().map(|e| {
        let of = |kind: DriveError| e.drives.get(&kind).copied().unwrap_or(0);
        json!({
            "drives": {
                "bad_block": of(DriveError::BadBlock),
                "failure_predicted": of(DriveError::Failing),
                "controller": of(DriveError::Controller),
                "paging": of(DriveError::Paging),
                "retried": of(DriveError::Retried),
                "reset": of(DriveError::Reset),
                "file_system": of(DriveError::FileSystem),
                "other": of(DriveError::Other),
            },
            "hardware_corrected": e.corrected,
            "hardware_not_corrected": e.uncorrected,
            "log_begins": e.log_from.and_then(utc),
        })
    });
    // Each once: a board has the same driver on dozens of its bridges.
    let mut drivers: Vec<Value> = Vec::new();
    for d in read.drivers.iter().map(driver) {
        if !drivers.contains(&d) {
            drivers.push(d);
        }
    }
    let slow: Vec<String> = read
        .startup
        .slow
        .iter()
        .map(|n| personal.redact(n))
        .collect();
    json!({
        "format": 1,
        "made_by": concat!("VANTA ", env!("CARGO_PKG_VERSION")),
        "made_at": utc(when.timestamp()),
        "score": {
            "value": score.score,
            "standing": match score.standing() {
                Standing::Good => "good",
                Standing::Look => "needs_a_look",
                Standing::Care => "needs_care",
            },
            "points_off": score.factors.iter().map(factor).collect::<Vec<_>>(),
        },
        "windows": i.build.as_ref().map(|b| json!({
            "edition": super::health_integrity::edition(b.windows_11(), &b.edition),
            "version": b.version,
            "build": format!("{}.{}", b.build, b.revision),
        })),
        "updates": i.updates.as_ref().map(|u| json!({
            "waiting": u.waiting.len(),
            "optional": u.optional.len(),
            "last_checked": u.checked.and_then(utc),
        })),
        "restart_needed": i
            .restart
            .iter()
            .any(|r| matches!(r, Restart::WindowsUpdate | Restart::Servicing)),
        "errors_last_30_days": errors,
        "device_problem_codes": i
            .devices
            .as_ref()
            .map(|d| d.iter().map(|p| p.code).collect::<Vec<_>>()),
        "drives": drives,
        "memory": read.memory.map(|u| json!({
            "total_bytes": u.total,
            "in_use_bytes": u.in_use(),
            "available_bytes": u.available,
            "in_use_percent": u.load(),
        })),
        "batteries": batteries,
        "temperatures_celsius": read.heat.now().iter().map(|(part, latest, highest)| json!({
            "part": part.key(),
            "now": latest,
            "highest": highest,
        })).collect::<Vec<_>>(),
        "startup": {
            "programs": read.startup.all,
            "on": read.startup.on,
            "high_impact": slow,
        },
        "drivers": drivers,
    })
}

fn driver(d: &Driver) -> Value {
    json!({
        "kind": match d.kind {
            Kind::Graphics => "graphics",
            Kind::Sound => "sound",
            Kind::Network => "network",
            Kind::Chipset => "chipset",
        },
        "device": d.device,
        "maker": drivers::vendor(&d.provider),
        "version": d.version,
        "date": d.date.map(|day| format!("{:04}-{:02}-{:02}", day.year, day.month, day.day)),
    })
}

fn factor(f: &Factor) -> Value {
    let (what, detail) = match f {
        Factor::Replace(model) => ("drive_to_replace", json!(model)),
        Factor::Watch(model) => ("drive_to_watch", json!(model)),
        Factor::Full(letter) => ("volume_nearly_full", json!(letter.to_string())),
        Factor::Failing => ("drive_failure_predicted", Value::Null),
        Factor::DriveErrors(n) => ("drive_errors", json!(n)),
        Factor::DriveRetries(n) => ("drive_retries", json!(n)),
        Factor::HardwareErrors(n) => ("hardware_errors_not_corrected", json!(n)),
        Factor::CorrectedErrors(n) => ("hardware_errors_corrected", json!(n)),
        Factor::Devices(n) => ("devices_not_working", json!(n)),
        Factor::Updates(n) => ("updates_waiting", json!(n)),
        Factor::Restart => ("restart_waiting", Value::Null),
        Factor::Battery(lost) => ("battery_worn_percent", json!(lost)),
        Factor::Memory(used) => ("memory_in_use_percent", json!(used)),
        Factor::Startup(n) => ("slow_startup_programs", json!(n)),
        Factor::Hot => ("slowed_for_heat", Value::Null),
    };
    json!({ "what": what, "detail": detail, "points": f.points() })
}

/// A picture, 8 bits a channel, red first.
#[derive(Debug, Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Something on the page, where it goes in DIPs of the page as laid out.
enum Mark {
    Text(Rc<TextLayout>, f32, f32, Color),
    /// A hairline from one x to the other.
    Rule(f32, f32, f32, Color),
    Dot(f32, f32, Color),
    /// The score's ring: its middle, how much of it is filled, its colours.
    Ring(f32, f32, f32, Color, Color),
}

fn colour(tone: Tone) -> Color {
    match tone {
        Tone::Ok => status(OK, Theme::Light),
        Tone::Warn => status(WARN, Theme::Light),
        Tone::Danger => status(DANGER, Theme::Light),
        _ => LINE_STRONG.get(Theme::Light),
    }
}

/// The page laid out in `page`: what is on it and where the last of it
/// ends.
struct Layout<'a> {
    text: &'a Text,
    rtl: bool,
    page: Size,
    marks: Vec<Mark>,
}

impl Layout<'_> {
    fn para(&self) -> Para {
        Para::new(if self.rtl {
            Direction::Rtl
        } else {
            Direction::Ltr
        })
    }

    /// A box `w` wide, `start` from the page's start edge: its left edge.
    fn left(&self, start: f32, w: f32) -> f32 {
        if self.rtl {
            self.page.w - start - w
        } else {
            start
        }
    }

    /// Text in a box: how tall it is.
    fn put(
        &mut self,
        said: &str,
        style: Style,
        para: Para,
        colour: Color,
        (start, y, w): (f32, f32, f32),
    ) -> Result<f32> {
        if said.is_empty() {
            return Ok(0.0);
        }
        let laid = self.text.layout(said, style, para, w)?;
        let h = laid.size().h;
        let x = self.left(start, w);
        self.marks.push(Mark::Text(laid, x, y, colour));
        Ok(h)
    }

    /// `said` and, at the end of the line, `value`: how tall.
    fn pair(
        &mut self,
        said: &str,
        value: &str,
        (start, y, w): (f32, f32, f32),
        dot: Option<Color>,
    ) -> Result<f32> {
        let (primary, secondary) = (
            TEXT_PRIMARY.get(Theme::Light),
            TEXT_SECONDARY.get(Theme::Light),
        );
        let mut end = 0.0;
        if !value.is_empty() {
            let para = self.para().single_line();
            // A little over what it measures: never cut.
            let vw = self
                .text
                .measure(value, Style::BODY, para, f32::INFINITY)?
                .w
                .ceil()
                + 1.0;
            self.put(
                value,
                Style::BODY,
                para.align(TextAlign::End),
                secondary,
                (start + w - vw, y, vw),
            )?;
            end = vw + space::SCALE[3];
            if let Some(c) = dot {
                let h = self
                    .text
                    .measure(value, Style::BODY, para, f32::INFINITY)?
                    .h;
                let at = start + w - vw - space::SCALE[2];
                let x = if self.rtl { self.page.w - at } else { at };
                self.marks.push(Mark::Dot(x, y + h / 2.0, c));
                end += space::SCALE[3];
            }
        }
        let para = self.para();
        self.put(said, Style::BODY, para, primary, (start, y, w - end))
    }

    fn column(&mut self, sections: &[Section], start: f32, mut y: f32, w: f32) -> Result<f32> {
        let secondary = TEXT_SECONDARY.get(Theme::Light);
        for (i, s) in sections.iter().enumerate() {
            if i > 0 {
                y += space::SCALE[5];
            }
            let para = self.para();
            y += self.put(
                &s.title,
                Style::BODY_STRONG,
                para,
                TEXT_PRIMARY.get(Theme::Light),
                (start, y, w),
            )?;
            y += space::SCALE[1];
            let x = self.left(start, w);
            self.marks
                .push(Mark::Rule(x, x + w, y, LINE_STRONG.get(Theme::Light)));
            y += space::SCALE[2];
            for (i, l) in s.lines.iter().enumerate() {
                if i > 0 {
                    y += space::SCALE[2];
                }
                let dot = (l.tone != Tone::Neutral).then(|| colour(l.tone));
                y += self.pair(&l.name, &l.value, (start, y, w), dot)?;
                y += self.put(&l.caption, Style::CAPTION, para, secondary, (start, y, w))?;
            }
        }
        Ok(y)
    }

    /// Everything: where the last of it ends.
    fn all(&mut self, s: &Sheet) -> Result<f32> {
        let (primary, secondary) = (
            TEXT_PRIMARY.get(Theme::Light),
            TEXT_SECONDARY.get(Theme::Light),
        );
        let w = self.page.w - 2.0 * MARGIN;
        let para = self.para();
        let mut y = MARGIN;
        let half = w / 2.0;
        self.put(
            &s.made_by,
            Style::CAPTION,
            para.align(TextAlign::End),
            secondary,
            (MARGIN + half, y, half),
        )?;
        y += self.put(&s.title, Style::DISPLAY, para, primary, (MARGIN, y, half))?;
        y += self.put(&s.when, Style::BODY, para, secondary, (MARGIN, y, w))?;
        y += space::SCALE[5];

        // The score and what takes points off it.
        let ring = chart::GAUGE;
        let x = self.left(MARGIN, ring);
        let fill = colour(s.tone);
        let top = y;
        let gap = space::SCALE[6];
        let (start, tw) = (MARGIN + ring + gap, w - ring - gap);
        y += self.put(&s.standing, Style::TITLE, para, primary, (start, y, tw))?;
        y += self.put(&s.sentence, Style::BODY, para, secondary, (start, y, tw))?;
        y += space::SCALE[2];
        for (said, points) in &s.factors {
            y += self.pair(said, points, (start, y, tw), None)?;
            y += space::SCALE[1];
        }
        let tall = (y - top).max(ring);
        let middle = Vector2 {
            X: x + ring / 2.0,
            Y: top + ring / 2.0,
        };
        self.marks.push(Mark::Ring(
            middle.X,
            middle.Y,
            s.score as f32 / 100.0,
            fill,
            soft(fill, Theme::Light),
        ));
        let centred = para.single_line().align(TextAlign::Center);
        let figure = s.score.to_string();
        let big = Style::DISPLAY.number();
        let h = self.text.measure(&figure, big, centred, ring)?.h;
        self.put(
            &figure,
            big,
            centred,
            primary,
            (MARGIN, middle.Y - h / 2.0, ring),
        )?;
        self.put(
            tr("of 100"),
            Style::CAPTION,
            centred,
            secondary,
            (MARGIN, middle.Y + h / 2.0, ring),
        )?;
        y = top + tall + space::SCALE[5];
        self.marks.push(Mark::Rule(
            MARGIN,
            self.page.w - MARGIN,
            y,
            LINE_SUBTLE.get(Theme::Light),
        ));
        y += space::SCALE[5];

        let gap = space::SCALE[6];
        let cw = (w - gap) / 2.0;
        let first = self.column(&s.columns[0], MARGIN, y, cw)?;
        let second = self.column(&s.columns[1], MARGIN + cw + gap, y, cw)?;
        Ok(first.max(second) + MARGIN)
    }
}

/// Whether all of `s` is on the page (tests of the Arabic words).
pub fn fits(s: &Sheet, rtl: bool) -> Result<bool> {
    let text = Text::new()?;
    let (_, _, fits) = laid(&text, s, rtl)?;
    Ok(fits)
}

/// How large the page is drawn: the largest it fits at whole.
fn laid<'a>(text: &'a Text, s: &Sheet, rtl: bool) -> Result<(Layout<'a>, f32, bool)> {
    let mut last = None;
    for scale in SIZES {
        let page = Size::new(PAPER.w / scale, PAPER.h / scale);
        let mut layout = Layout {
            text,
            rtl,
            page,
            marks: Vec::new(),
        };
        let end = layout.all(s)?;
        let fits = end <= page.h;
        last = Some((layout, scale, fits));
        if fits {
            break;
        }
    }
    last.ok_or_else(|| windows::Win32::Foundation::E_UNEXPECTED.into())
}

/// The score's ring, as the page's gauge has it: open at the bottom,
/// filled from its start side.
fn arc(
    factory: &ID2D1Factory,
    dc: &ID2D1DeviceContext,
    middle: Vector2,
    share: f32,
    rtl: bool,
    c: Color,
) -> Result<()> {
    if share <= 0.0 {
        return Ok(());
    }
    let r = (chart::GAUGE - chart::GAUGE_STROKE) / 2.0;
    let open = (1.0 - chart::GAUGE_SWEEP) * 180.0;
    let at = |degrees: f32| {
        // Clockwise from the bottom.
        let (sin, cos) = degrees.to_radians().sin_cos();
        Vector2 {
            X: middle.X + if rtl { r * sin } else { -r * sin },
            Y: middle.Y + r * cos,
        }
    };
    let sweep = chart::GAUGE_SWEEP * 360.0 * share.min(1.0);
    // SAFETY: geometry and brush made for this draw, on this thread; the
    // sink is closed before the path is drawn.
    unsafe {
        let path = factory.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(at(open), D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: at(open + sweep),
            size: D2D_SIZE_F {
                width: r,
                height: r,
            },
            rotationAngle: 0.0,
            sweepDirection: if rtl {
                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
            } else {
                D2D1_SWEEP_DIRECTION_CLOCKWISE
            },
            arcSize: if sweep > 180.0 {
                D2D1_ARC_SIZE_LARGE
            } else {
                D2D1_ARC_SIZE_SMALL
            },
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        let round = factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                miterLimit: 1.0,
                dashStyle: D2D1_DASH_STYLE_SOLID,
                dashOffset: 0.0,
            },
            None,
        )?;
        let brush = dc.CreateSolidColorBrush(&d2d(c), None)?;
        dc.DrawGeometry(&path, &brush, chart::GAUGE_STROKE, &round);
    }
    Ok(())
}

/// COM on this thread for as long as it lives.
struct Com(bool);

impl Com {
    fn new() -> Self {
        // SAFETY: no reserved argument; balanced by Drop on this thread.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances the successful call of `new`.
            unsafe { CoUninitialize() };
        }
    }
}

/// The page drawn, in `font` and `digits`, right to left when `rtl`.
pub fn draw(s: &Sheet, rtl: bool, font: &UiFont, digits: Digits) -> Result<Picture> {
    let _com = Com::new();
    let text = Text::new()?;
    text.set_typography(font, digits)?;
    let (layout, scale, _) = laid(&text, s, rtl)?;
    let (width, height) = (
        (PAPER.w * PIXELS).round() as u32,
        (PAPER.h * PIXELS).round() as u32,
    );
    let stride = width * 4;
    let mut bgra = vec![0u8; stride as usize * height as usize];
    // SAFETY: everything is made and used on this thread; the buffer is
    // sized for the bitmap's stride and height.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = wic.CreateBitmap(
            width,
            height,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapCacheOnLoad,
        )?;
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateWicBitmapRenderTarget(
            &bitmap,
            &D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * PIXELS,
                dpiY: 96.0 * PIXELS,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            },
        )?;
        let dc: ID2D1DeviceContext = target.cast()?;
        dc.BeginDraw();
        dc.Clear(Some(&d2d(BG_RAISED.get(Theme::Light))));
        dc.SetTransform(&Matrix3x2::scale(scale, scale));
        let drawn = marks(&factory, &dc, &layout);
        dc.EndDraw(None, None)?;
        drawn?;
        bitmap.CopyPixels(std::ptr::null(), stride, &mut bgra)?;
    }
    // The page is opaque: its colours as they are.
    let rgb = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0]])
        .collect();
    Ok(Picture { width, height, rgb })
}

fn marks(factory: &ID2D1Factory, dc: &ID2D1DeviceContext, layout: &Layout<'_>) -> Result<()> {
    for m in &layout.marks {
        match m {
            Mark::Text(laid, x, y, c) => laid.draw(dc, *x, *y, *c)?,
            Mark::Rule(from, to, y, c) => {
                // SAFETY: Direct2D calls in BeginDraw, with a brush made
                // for them.
                unsafe {
                    let brush = dc.CreateSolidColorBrush(&d2d(*c), None)?;
                    dc.DrawLine(
                        Vector2 { X: *from, Y: *y },
                        Vector2 { X: *to, Y: *y },
                        &brush,
                        1.0,
                        None,
                    );
                }
            }
            Mark::Dot(x, y, c) => {
                let r = sidebar::DOT / 2.0;
                // SAFETY: as above.
                unsafe {
                    let brush = dc.CreateSolidColorBrush(&d2d(*c), None)?;
                    dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: *x, Y: *y },
                            radiusX: r,
                            radiusY: r,
                        },
                        &brush,
                    );
                }
            }
            Mark::Ring(x, y, share, full, track) => {
                let middle = Vector2 { X: *x, Y: *y };
                arc(factory, dc, middle, 1.0, layout.rtl, *track)?;
                arc(factory, dc, middle, *share, layout.rtl, *full)?;
            }
        }
    }
    Ok(())
}

/// The picture as a PNG file.
pub fn png(p: &Picture) -> std::io::Result<Vec<u8>> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::ImageEncoder;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Default, FilterType::Adaptive)
        .write_image(&p.rgb, p.width, p.height, image::ExtendedColorType::Rgb8)
        .map_err(std::io::Error::other)?;
    Ok(out)
}

/// A PNG's image data: its `IDAT` chunks together.
fn image_data(png: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut at = 8;
    while let Some(head) = png.get(at..at + 8) {
        let n = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        if &head[4..] == b"IDAT" {
            if let Some(data) = png.get(at + 8..at + 8 + n) {
                out.extend_from_slice(data);
            }
        }
        // Its length, its name, its data and its checksum.
        at += 12 + n;
    }
    out
}

/// The picture as a one-page A4 PDF titled `title`. PDF's Flate filter
/// with the PNG predictors reads a PNG's data as it is (PDF 1.4, 3.3.3),
/// so the page is as sharp as the picture.
pub fn pdf(p: &Picture, title: &str, arabic: bool) -> std::io::Result<Vec<u8>> {
    let data = image_data(&png(p)?);
    let hex: String = std::iter::once(0xFEFF)
        .chain(title.encode_utf16())
        .map(|u| format!("{u:04X}"))
        .collect();
    let (w, h) = (595.28, 841.89);
    let draw = format!("q {w} 0 0 {h} 0 0 cm /Page Do Q");
    let mut image = format!(
        "<< /Type /XObject /Subtype /Image /Width {0} /Height {1} /ColorSpace /DeviceRGB \
         /BitsPerComponent 8 /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors 3 \
         /BitsPerComponent 8 /Columns {0} >> /Length {2} >>\nstream\n",
        p.width,
        p.height,
        data.len()
    )
    .into_bytes();
    image.extend_from_slice(&data);
    image.extend_from_slice(b"\nendstream");
    let language = if arabic { "ar" } else { "en" };
    let objects: [Vec<u8>; 6] = [
        format!(
            "<< /Type /Catalog /Pages 2 0 R /Lang ({language}) \
             /ViewerPreferences << /DisplayDocTitle true >> >>"
        )
        .into_bytes(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] \
             /Resources << /XObject << /Page 4 0 R >> >> /Contents 5 0 R >>"
        )
        .into_bytes(),
        image,
        format!("<< /Length {} >>\nstream\n{draw}\nendstream", draw.len()).into_bytes(),
        format!(
            "<< /Title <{hex}> /Producer (VANTA {}) >>",
            env!("CARGO_PKG_VERSION")
        )
        .into_bytes(),
    ];
    let mut out = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut places = Vec::new();
    for (i, object) in objects.iter().enumerate() {
        places.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(object);
        out.extend_from_slice(b"\nendobj\n");
    }
    let table = out.len();
    let count = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for at in &places {
        out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {count} /Root 1 0 R /Info 6 0 R >>\nstartxref\n{table}\n%%EOF\n"
        )
        .as_bytes(),
    );
    Ok(out)
}

/// What a file's name says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Png,
    Json,
}

impl Format {
    /// By its extension; a PDF for any other.
    pub fn of(path: &Path) -> Format {
        let is = |e: &str| path.extension().is_some_and(|x| x.eq_ignore_ascii_case(e));
        if is("png") {
            Format::Png
        } else if is("json") {
            Format::Json
        } else {
            Format::Pdf
        }
    }
}

/// The file's name for a report made at `when`.
pub fn file_name(when: DateTime<Local>) -> String {
    format!("vanta-health-{}.pdf", when.format("%Y%m%d-%H%M"))
}

/// The report as a file of `format`.
pub fn bytes(
    format: Format,
    read: &Read,
    when: DateTime<Local>,
    personal: &Personal,
) -> std::io::Result<Vec<u8>> {
    let score = read.score(when.timestamp());
    if format == Format::Json {
        return serde_json::to_vec_pretty(&json(read, &score, when, personal))
            .map_err(std::io::Error::other);
    }
    let s = sheet(read, &score, when, personal);
    let arabic = is_arabic();
    let stored = vanta_core::paths::data_dir()
        .map(|dir| vanta_core::settings::load_settings(&dir))
        .unwrap_or_default();
    let draw_it = || -> Result<Picture> {
        let font = super::typography::font(&stored.ui_font, Text::new()?.fonts());
        draw(&s, arabic, &font, super::typography::digits(&stored.digits))
    };
    let picture = draw_it().map_err(std::io::Error::other)?;
    match format {
        Format::Png => png(&picture),
        _ => pdf(&picture, &format!("{}, {}", s.title, s.when), arabic),
    }
}

/// Whether a report is being exported: a second press waits for it.
static EXPORTING: AtomicBool = AtomicBool::new(false);

/// Export…: asks where and as what, writes the report there and shows it
/// in Explorer, on a thread of its own; one that cannot be written is
/// said.
pub fn export() {
    let Some(read) = Read::now() else {
        return;
    };
    if EXPORTING.swap(true, Ordering::SeqCst) {
        return;
    }
    let owner = Owner::clicked();
    let started = std::thread::Builder::new()
        .name("vanta-health-report".into())
        .spawn(move || {
            struct Done;
            impl Drop for Done {
                fn drop(&mut self) {
                    EXPORTING.store(false, Ordering::SeqCst);
                }
            }
            let _done = Done;
            let when = Local::now();
            let to = file_dialog::over(owner, |d| {
                let mut d = d
                    .set_file_name(file_name(when))
                    .add_filter(file_dialog::kind(tr("PDF document")), &["pdf"])
                    .add_filter(file_dialog::kind(tr("PNG picture")), &["png"])
                    .add_filter(file_dialog::kind(tr("JSON file")), &["json"]);
                if let Some(folder) = crate::report::start_folder() {
                    d = d.set_directory(folder);
                }
                d.save_file()
            });
            let Some(to) = to else {
                return;
            };
            let written = bytes(Format::of(&to), &read, when, &Personal::from_env())
                .and_then(|b| vanta_core::settings::write_whole(&to, b));
            match written {
                Ok(()) => crate::report::show_in_explorer(&to),
                Err(e) => {
                    crate::log::error("the health report was not saved", &e);
                    super::toasts::say(tr("The report was not saved"), &e.to_string());
                }
            }
        });
    if let Err(e) = started {
        EXPORTING.store(false, Ordering::SeqCst);
        crate::log::error("health", &e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::health_heat::{Heat, Session};
    use crate::home::health_score::Starts;
    use chrono::TimeZone;
    use vanta_health::battery::{Battery, Day, Power};
    use vanta_health::drives::{Health, Reason, Volume};
    use vanta_health::integrity::{Build, Errors, Integrity, Problem, Updates};
    use vanta_health::memory::Usage;

    const GB: u64 = 1 << 30;

    fn disk(model: &str, verdict: Verdict) -> Drive {
        Drive {
            number: 0,
            model: model.into(),
            bus: Bus::Nvme,
            solid: Some(true),
            size: 477 * GB,
            volumes: vec![Volume {
                letter: 'C',
                total: 477 * GB,
                free: 30 * GB,
                ntfs: true,
            }],
            health: Some(Health {
                life: Some(97),
                celsius: Some(40),
                verdict: Some(verdict),
                reasons: vec![Reason::TooHot],
                ..Health::default()
            }),
            trim: Some(true),
        }
    }

    fn read() -> Read {
        let mut heat = Session::default();
        for (cpu, at) in [(71.0, 1), (54.0, 2)] {
            let h = Heat {
                cpu: Some(cpu),
                ..Heat::default()
            };
            heat.take(h, at);
        }
        Read {
            drives: vec![disk("Fast NVMe 512GB", Verdict::Watch)],
            memory: Some(Usage {
                total: 16 * GB,
                available: 6 * GB,
                committed: 14 * GB,
                commit_limit: 32 * GB,
                standby: None,
            }),
            startup: Starts {
                on: 9,
                all: 14,
                slow: vec!["Chat for fperson".into(), "Store".into()],
            },
            batteries: vec![Battery {
                name: "Cell".into(),
                maker: "Maker".into(),
                chemistry: None,
                in_mwh: true,
                design: 55_000,
                full: 41_250,
                cycles: Some(416),
                now: None,
                rate: None,
                voltage: None,
                power: Power::Unknown,
            }],
            heat,
            integrity: Integrity {
                build: Some(Build {
                    version: "26H2".into(),
                    build: 26_300,
                    revision: 7462,
                    edition: "Core".into(),
                }),
                updates: Some(Updates {
                    waiting: vec!["An update".into()],
                    checked: Some(Local::now().timestamp()),
                    ..Updates::default()
                }),
                errors: Some(Errors::default()),
                devices: Some(vec![Problem {
                    name: "Headset of Fperson".into(),
                    code: 43,
                }]),
                ..Integrity::default()
            },
            drivers: vec![Driver {
                kind: Kind::Graphics,
                device: "NVIDIA GeForce RTX 4070".into(),
                provider: "NVIDIA".into(),
                version: "32.0.15.6094".into(),
                date: Some(Day {
                    year: 2024,
                    month: 8,
                    day: 14,
                }),
            }],
        }
    }

    fn personal() -> Personal {
        Personal::from_vars(|name| match name {
            "USERNAME" => Some("fperson".into()),
            "COMPUTERNAME" => Some("FAKE-PC".into()),
            _ => None,
        })
    }

    fn when() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 22, 20, 41, 0).unwrap()
    }

    fn made(read: &Read) -> Sheet {
        sheet(read, &read.score(0), when(), &personal())
    }

    /// Eight drives with long names and everything wrong at once.
    fn much() -> Read {
        let mut r = read();
        r.drives = (0..8)
            .map(|i| {
                let mut d = disk(
                    &format!("A Maker With A Long Name Portable Solid State Drive {i} 2TB"),
                    Verdict::ReplaceSoon,
                );
                d.volumes = "CDEFG"
                    .chars()
                    .map(|letter| Volume {
                        letter,
                        total: 900 * GB,
                        free: 10 * GB,
                        ntfs: true,
                    })
                    .collect();
                d
            })
            .collect();
        r.batteries = vec![r.batteries[0].clone(), r.batteries[0].clone()];
        r.startup.slow = (0..12).map(|i| format!("A program number {i}")).collect();
        let e = Errors {
            drives: [
                DriveError::BadBlock,
                DriveError::Failing,
                DriveError::Controller,
                DriveError::Paging,
                DriveError::Retried,
                DriveError::Reset,
                DriveError::FileSystem,
                DriveError::Other,
            ]
            .into_iter()
            .map(|k| (k, 1_000))
            .collect(),
            last_drive: Some(1_000_000_000),
            corrected: 5,
            uncorrected: 2,
            last_hardware: Some(1_000_000_000),
            log_from: Some(1_000_000_000),
        };
        r.integrity.errors = Some(e);
        r.integrity.restart = vec![
            Restart::WindowsUpdate,
            Restart::Servicing,
            Restart::Files(9),
        ];
        let card = r.drivers[0].clone();
        r.drivers = vec![card.clone(), card];
        r
    }

    #[test]
    fn the_page_says_what_the_cards_say() {
        crate::i18n::set_language("en");
        let r = read();
        let s = made(&r);
        assert_eq!(s.when.replace(' ', "\u{A0}"), dated(when().timestamp()));
        assert!(s.when.starts_with("22 December 2026, "), "{}", s.when);
        // Watch 20, a volume nearly full 10, a worn battery 10, a device
        // 5, an update 5, two slow programs 4.
        assert_eq!((s.score, s.standing.as_str()), (46, "Needs care"));
        assert_eq!(s.sentence, "6 things take points off.");
        assert_eq!(
            s.factors[0],
            ("Keep an eye on Fast NVMe 512GB".into(), "20 points".into())
        );
        let titles =
            |c: usize| -> Vec<&str> { s.columns[c].iter().map(|x| x.title.as_str()).collect() };
        assert_eq!(
            titles(0),
            ["Drives", "Memory", "Battery", "Temperatures & fans"]
        );
        assert_eq!(
            titles(1),
            [
                "Windows",
                "Errors in the last 30 days",
                "Startup",
                "The graphics card's driver"
            ]
        );
        let line = |c: usize, title: &str, name: &str| -> Line {
            s.columns[c]
                .iter()
                .find(|x| x.title == title)
                .and_then(|x| x.lines.iter().find(|l| l.name == name))
                .unwrap_or_else(|| panic!("no {name}"))
                .clone()
        };
        let d = line(0, "Drives", "Fast NVMe 512GB");
        assert_eq!((d.value.as_str(), d.tone), ("Watch", Tone::Warn));
        assert_eq!(
            d.caption,
            "NVMe SSD · 477 GB · Life left: 97% · 40°C\nC: 30.0 GB free\n\
             It has been hotter than its maker allows."
        );
        assert_eq!(line(0, "Memory", "In use").value, "63%");
        assert_eq!(line(0, "Battery", "Capacity").value, "75.0%");
        let t = line(0, "Temperatures & fans", "Processor");
        assert_eq!(
            (t.value.as_str(), t.caption.as_str()),
            ("54°C", "Highest: 71°C")
        );
        assert_eq!(
            line(1, "Startup", "Start with Windows now").value,
            "9 of 14"
        );
        assert_eq!(
            line(1, "The graphics card's driver", "NVIDIA GeForce RTX 4070").value,
            "560.94"
        );
        let d = line(1, "Windows", "Devices with a problem");
        assert_eq!(
            (d.value.as_str(), d.caption.as_str()),
            ("1", "Device Manager's code: 43")
        );
        assert_eq!(
            sentences("Bad blocks: 1. Last: 9 May 2026, 1:00 PM."),
            "Bad blocks: 1.\nLast: 9 May 2026, 1:00 PM."
        );
        // Read on another day: a whole date, never "Today".
        let u = line(1, "Windows", "Updates");
        let at = r
            .integrity
            .updates
            .as_ref()
            .and_then(|u| u.checked)
            .unwrap();
        assert!(u.caption.contains(&dated(at)), "{}", u.caption);
        // A computer without a battery has no such section.
        let mut r = r;
        r.batteries.clear();
        assert!(!made(&r).columns[0].iter().any(|x| x.title == "Battery"));
    }

    #[test]
    fn the_json_has_the_figures_themselves() {
        let r = read();
        let j = json(&r, &r.score(0), when(), &personal());
        assert_eq!(j["score"]["value"], 46);
        assert_eq!(j["score"]["standing"], "needs_care");
        assert_eq!(j["score"]["points_off"][0]["what"], "drive_to_watch");
        assert_eq!(j["score"]["points_off"][0]["points"], 20);
        assert_eq!(j["drives"][0]["volumes"][0]["free_bytes"], 30 * GB);
        assert_eq!(j["drives"][0]["life_left_percent"], 97);
        assert_eq!(j["drives"][0]["written_bytes"], Value::Null);
        assert_eq!(j["batteries"][0]["worn_percent"], 25.0);
        assert_eq!(j["temperatures_celsius"][0]["highest"], 71.0);
        assert_eq!(j["windows"]["build"], "26300.7462");
        assert_eq!(j["device_problem_codes"], json!([43]));
        assert_eq!(j["drivers"][0]["date"], "2024-08-14");
        assert_eq!(j["restart_needed"], false);
        // The same driver on two devices is said once.
        let mut r = r;
        r.drivers.push(r.drivers[0].clone());
        let j = json(&r, &r.score(0), when(), &personal());
        assert_eq!(j["drivers"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn neither_names_the_person_nor_a_device_that_can() {
        crate::i18n::set_language("en");
        let r = read();
        let page = format!("{:?}", made(&r)).to_lowercase();
        let figures = json(&r, &r.score(0), when(), &personal())
            .to_string()
            .to_lowercase();
        for said in [page, figures] {
            assert!(!said.contains("fperson"), "{said}");
            assert!(!said.contains("headset"), "{said}");
            assert!(said.contains("store"));
        }
    }

    #[test]
    fn all_of_it_is_on_one_page_and_nothing_is_cut() {
        crate::i18n::set_language("en");
        let text = Text::new().unwrap();
        for rtl in [false, true] {
            let (_, scale, fits) = laid(&text, &made(&read()), rtl).unwrap();
            assert!(fits && scale == 1.0, "{rtl}: {scale}");
            let s = made(&much());
            let (layout, scale, fits) = laid(&text, &s, rtl).unwrap();
            assert!(fits, "{rtl}: {scale}");
            for m in &layout.marks {
                if let Mark::Text(t, x, ..) = m {
                    let within =
                        *x >= MARGIN - 1.0 && *x + t.size().w <= layout.page.w - MARGIN + 1.0;
                    assert!(within, "{rtl}: {}", t.text());
                }
            }
        }
    }

    /// The darkest pixel's share of black in a band of the page.
    fn ink(p: &Picture, from: f32, to: f32) -> bool {
        let w = p.width as usize;
        let rows = ((MARGIN * PIXELS) as usize)..((MARGIN + 30.0) * PIXELS) as usize;
        rows.into_iter().any(|y| {
            ((from * w as f32) as usize..(to * w as f32) as usize)
                .any(|x| p.rgb[(y * w + x) * 3] < 90)
        })
    }

    #[test]
    fn the_picture_is_the_page_and_mirrors_right_to_left() {
        crate::i18n::set_language("en");
        let p = draw(&made(&read()), false, &UiFont::Bundled, Digits::Latin).unwrap();
        assert_eq!((p.width, p.height), (1985, 2808));
        assert_eq!(p.rgb.len(), 1985 * 2808 * 3);
        assert_eq!(p.rgb[..3], [255; 3], "white paper");
        assert!(ink(&p, 0.0, 0.3) && !ink(&p, 0.4, 0.6), "the title");
        let png = png(&p).unwrap();
        let back = image::load_from_memory(&png).unwrap().to_rgb8();
        assert_eq!(back.into_raw(), p.rgb);
        let p = draw(&made(&read()), true, &UiFont::Bundled, Digits::Latin).unwrap();
        assert!(ink(&p, 0.7, 1.0), "the title at the right");
    }

    #[test]
    fn the_pdf_is_one_page_with_its_parts_where_its_table_says() {
        let p = Picture {
            width: 4,
            height: 3,
            rgb: (0..36).collect(),
        };
        let file = pdf(&p, "تقرير", true).unwrap();
        let text = String::from_utf8_lossy(&file);
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.contains("/Count 1") && text.contains("/Lang (ar)"));
        assert!(text.contains("/Title <FEFF062A064206310"));
        let find = |what: &[u8]| {
            file.windows(what.len())
                .position(|w| w == what)
                .unwrap_or_else(|| panic!("no {}", String::from_utf8_lossy(what)))
        };
        let table = find(b"\nxref\n") + 1;
        let said = &text[text.rfind("startxref\n").unwrap() + 10..];
        assert_eq!(said.lines().next().unwrap(), table.to_string());
        let rows: Vec<String> = file[table..]
            .split(|b| *b == b'\n')
            .skip(3)
            .take(6)
            .map(|l| String::from_utf8_lossy(l).into_owned())
            .collect();
        for (i, row) in rows.iter().enumerate() {
            let at: usize = row[..10].parse().unwrap();
            let head = format!("{} 0 obj\n", i + 1);
            assert!(file[at..].starts_with(head.as_bytes()), "{row}");
        }
        // The page's picture is the PNG's own data.
        let data = image_data(&png(&p).unwrap());
        assert!(!data.is_empty());
        let start = find(b">>\nstream\n") + 10;
        assert_eq!(&file[start..start + data.len()], &data[..]);
        assert!(file[start + data.len()..].starts_with(b"\nendstream"));
    }

    #[test]
    fn the_name_chosen_says_what_is_written() {
        assert_eq!(file_name(when()), "vanta-health-20261222-2041.pdf");
        for (name, format) in [
            ("a.pdf", Format::Pdf),
            ("a.PNG", Format::Png),
            ("a.b.json", Format::Json),
            ("a", Format::Pdf),
        ] {
            assert_eq!(Format::of(Path::new(name)), format);
        }
    }
}
