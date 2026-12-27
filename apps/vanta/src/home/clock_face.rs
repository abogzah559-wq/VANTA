//! The clock's faces (`04` S2), as a list of marks: where each piece of
//! text, the bar of colour, the plate, the flip cards and the dial's hands
//! go for the chosen options ([`lay`]), then drawn with Direct2D
//! ([`paint`]). The faces are 0.1.0's (`clock_face.rs`) laid out for a
//! 48-DIP bar, every length scaled by the bar's depth; Large's sizes are
//! his picture's; Stacked, Minimal and Analog are the plan's additions
//! (`_dev/research/S2-clock.md`). Laying out measures text through a
//! function, so it is tested anywhere.

#![allow(unsafe_code)]

use vanta_core::bar_look::Rgb;
use vanta_core::clock::{self as model, AmPm, BarSide, Clock, Digits, Face, Now, Order, Words};

/// The bar's depth the faces are laid out for, DIPs (Windows 11's).
pub const HEIGHT: f32 = 48.0;
/// Room left clear at each end of a face: 0.1.0's 10 DIP, on the spacing
/// scale (`02`), the smaller step.
const PAD: f32 = vanta_ui::tokens::space::SCALE[2];

/// What a piece of text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The time's figures: every figure as wide.
    Time,
    /// AM or PM.
    Small,
    /// The date and the weekday.
    Date,
    /// A flip card's figures, in the family's semi-condensed width, the
    /// one less without its foot (his flip picture's).
    Card,
}

/// How a piece of text is set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Type {
    pub size: f32,
    /// 100 to 900.
    pub weight: u16,
    pub role: Role,
}

/// A measured piece of text: its width, and how tall its capitals and
/// figures stand.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
    pub width: f32,
    pub cap: f32,
}

/// What laying out needs from outside.
pub struct Setting<'a> {
    /// The bar's depth, DIPs.
    pub depth: f32,
    /// The UI is in Arabic: AM and PM before the figures.
    pub arabic: bool,
    /// The screen's edge (the clock's outer side) is on the left.
    pub outer_left: bool,
    /// The bar is light.
    pub light: bool,
    /// The time shows 24 hours.
    pub h24: bool,
    pub words: Words<'a>,
    /// The bar's text colour, and the app's accent.
    pub ink: Rgb,
    pub accent: Rgb,
    pub measure: &'a dyn Fn(&str, Type) -> Ink,
}

/// A piece of the drawing.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    /// Text whose left edge is at `x` and whose baseline is at `base`.
    Text {
        text: String,
        x: f32,
        base: f32,
        ty: Type,
        rgb: Rgb,
        alpha: f32,
    },
    /// A rectangle, its corners rounded `radius`.
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        rgb: Rgb,
        alpha: f32,
    },
    Dot {
        cx: f32,
        cy: f32,
        r: f32,
        rgb: Rgb,
        alpha: f32,
    },
    /// A hand of the dial from its centre, `angle` degrees clockwise from
    /// twelve, round at its ends.
    Hand {
        cx: f32,
        cy: f32,
        angle: f32,
        length: f32,
        width: f32,
        rgb: Rgb,
    },
}

/// A flip card: where it is and what it shows (the turn is drawn over
/// it, [`super::clock`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub fill: Rgb,
    pub seam: Rgb,
    pub text: String,
    pub ty: Type,
    pub rgb: Rgb,
}

/// A face laid out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub width: f32,
    pub height: f32,
    /// The plate behind the face, when it has one: x, y, w, h, radius.
    pub plate: Option<(f32, f32, f32, f32, f32)>,
    pub marks: Vec<Mark>,
    pub cards: Vec<Card>,
}

/// `text` with Arabic-Indic digits when the clock shows them.
pub fn with_digits(text: &str, digits: Digits) -> String {
    match digits {
        Digits::Latin => text.to_owned(),
        Digits::ArabicIndic => text
            .chars()
            .map(|c| match c.to_digit(10) {
                Some(d) if c.is_ascii_digit() => char::from_u32(0x0660 + d).unwrap_or(c),
                _ => c,
            })
            .collect(),
    }
}

/// One line of a face's text: its pieces side by side.
struct Line {
    pieces: Vec<(String, Type, Rgb, f32)>,
    /// Between its pieces.
    gap: f32,
}

/// The faces' sizes and colours for `c` on bar `s`.
struct Pen<'a> {
    c: &'a Clock,
    s: &'a Setting<'a>,
    /// The bar's scale (depth / 48).
    u: f32,
    /// The time's and the date's scale.
    k: f32,
    kd: f32,
    marks: Vec<Mark>,
}

impl Pen<'_> {
    fn ink(&self, text: &str, ty: Type) -> Ink {
        if text.is_empty() {
            Ink {
                width: 0.0,
                cap: 0.0,
            }
        } else {
            (self.s.measure)(text, ty)
        }
    }

    fn heavy(&self, own: u16) -> u16 {
        self.c.weight.value().unwrap_or(own)
    }

    /// The smaller words follow a chosen weight two steps lighter.
    fn lighter(&self, own: u16) -> u16 {
        self.c
            .weight
            .value()
            .map_or(own, |w| w.saturating_sub(200).clamp(300, 600))
    }

    fn time_rgb(&self) -> Rgb {
        self.c.time_colour.unwrap_or(self.s.ink)
    }

    fn date_rgb(&self) -> (Rgb, f32) {
        match self.c.date_colour {
            Some(rgb) => (rgb, 1.0),
            None => (self.s.ink, 0.72),
        }
    }

    fn accent(&self) -> Rgb {
        self.c.accent.unwrap_or(self.s.accent)
    }

    /// `x` for a piece `w` wide whose near side is `from` from the face's
    /// outer end, in a face `width` wide.
    fn place(&self, width: f32, from: f32, w: f32) -> f32 {
        if self.s.outer_left {
            from
        } else {
            width - from - w
        }
    }

    fn text(&self, text: &str) -> String {
        with_digits(text, self.c.digits)
    }

    /// The time's line: the figures with AM or PM (after them, before them
    /// in Arabic), set in `tt`.
    fn time_line(&self, now: &Now, tt: Type) -> Line {
        let time = self.text(&model::time_text(self.c, now, self.s.h24));
        let rgb = self.time_rgb();
        let mut pieces = vec![(time, tt, rgb, 1.0)];
        if let Some(a) = model::ampm_text(self.c, now, self.s.h24, &self.s.words) {
            let (ty, alpha) = match self.c.ampm {
                AmPm::Same => (tt, 1.0),
                _ => (
                    Type {
                        size: (tt.size * 0.48).max(9.0 * self.u),
                        weight: self.lighter(600),
                        role: Role::Small,
                    },
                    0.8,
                ),
            };
            let piece = (a.to_owned(), ty, rgb, alpha);
            if self.s.arabic {
                pieces.insert(0, piece);
            } else {
                pieces.push(piece);
            }
        }
        Line {
            pieces,
            gap: 4.0 * self.k,
        }
    }

    /// How wide `line` is, and how tall its tallest piece's capitals stand.
    fn measure(&self, line: &Line) -> (f32, f32) {
        let mut w = 0.0;
        let mut cap: f32 = 0.0;
        for (i, (text, ty, _, _)) in line.pieces.iter().enumerate() {
            let ink = self.ink(text, *ty);
            w += ink.width + if i > 0 { line.gap } else { 0.0 };
            cap = cap.max(ink.cap);
        }
        (w, cap)
    }

    /// The time line's width with every figure the widest, so the face
    /// keeps its width as the time changes.
    fn steady_width(&self, now: &Now, line: &Line, tt: Type) -> f32 {
        let (w, _) = self.measure(line);
        let shown = self.text(&model::time_text(self.c, now, self.s.h24));
        let widest = self.text(model::widest_time(self.c, self.s.h24));
        w - self.ink(&shown, tt).width + self.ink(&widest, tt).width.max(self.ink(&shown, tt).width)
    }

    /// Puts `line`'s pieces from `x`, on baseline `base`.
    fn put(&mut self, line: &Line, x: f32, base: f32) {
        let mut x = x;
        for (text, ty, rgb, alpha) in &line.pieces {
            let w = self.ink(text, *ty).width;
            self.marks.push(Mark::Text {
                text: text.clone(),
                x,
                base,
                ty: *ty,
                rgb: *rgb,
                alpha: *alpha,
            });
            x += w + line.gap;
        }
    }
}

/// The face for `now` (`c` already within its ranges).
pub fn lay(c: &Clock, now: &Now, s: &Setting) -> Drawn {
    let u = (s.depth / HEIGHT).max(0.1);
    let mut pen = Pen {
        c,
        s,
        u,
        k: f32::from(c.size) / 100.0 * u,
        kd: f32::from(c.date_size) / 100.0 * u,
        marks: Vec::new(),
    };
    let mut drawn = match c.face {
        Face::Flip => flip(&mut pen, now),
        Face::Line => one_line(&mut pen, now),
        Face::Analog => analog(&mut pen, now),
        _ => block(&mut pen, now),
    };
    drawn.height = s.depth;
    drawn.marks = std::mem::take(&mut pen.marks);
    drawn
}

/// Large, Thin, Stacked and Minimal: lines of text one over the other (or
/// the date beside the time), the bar of colour beside them.
fn block(pen: &mut Pen, now: &Now) -> Drawn {
    let (c, s, u, k, kd) = (pen.c, pen.s, pen.u, pen.k, pen.kd);
    let (time_size, time_weight, date_size, date_weight) = match c.face {
        // His picture: figures a third of the bar's height tall, regular
        // strokes, the date half as tall.
        Face::Large => (26.0, 400, 9.5, 400),
        Face::Thin => (25.0, 300, 11.0, 300),
        Face::Stacked => (16.0, 700, 9.5, 500),
        _ => (18.0, 600, 11.0, 500),
    };
    let tt = Type {
        size: time_size * k,
        weight: pen.heavy(time_weight),
        role: Role::Time,
    };
    let dt = Type {
        size: date_size * kd,
        weight: pen.lighter(date_weight),
        role: Role::Date,
    };
    let time_line = pen.time_line(now, tt);
    let (date_rgb, date_alpha) = match (c.face, c.date_colour) {
        // His picture: the date as bright as the time.
        (Face::Large, None) => (s.ink, 1.0),
        _ => pen.date_rgb(),
    };
    let mut dates: Vec<String> = Vec::new();
    // Beside the time there is room for one line of it.
    if c.face == Face::Stacked && c.order != Order::Beside {
        let weekday = model::weekday_text(c, now, &s.words);
        if !weekday.is_empty() {
            dates.push(pen.text(weekday));
            dates.push(pen.text(&model::date_without_weekday(c, now, &s.words)));
        }
    } else {
        let date = model::date_text(c, now, &s.words);
        if !date.is_empty() {
            dates.push(pen.text(&date));
        }
    }
    dates.retain(|d| !d.is_empty());
    let date_lines: Vec<Line> = dates
        .into_iter()
        .map(|d| Line {
            pieces: vec![(d, dt, date_rgb, date_alpha)],
            gap: 0.0,
        })
        .collect();
    let room = f32::from(c.spacing) / 10.0 * k;
    let (time_w, time_cap) = pen.measure(&time_line);
    let steady = pen.steady_width(now, &time_line, tt);
    let measured: Vec<(f32, f32)> = date_lines.iter().map(|l| pen.measure(l)).collect();
    let side = if c.face.has_bar() {
        c.bar
    } else {
        BarSide::Hidden
    };
    let bar_w = f32::from(c.bar_width) * u;
    // His picture: the bar 30 DIP from Large's text.
    let bar_gap = if c.face == Face::Large { 30.0 } else { 8.0 } * k;
    let bar_room = if side == BarSide::Hidden {
        0.0
    } else {
        bar_w + bar_gap
    };
    let pad = PAD * u;
    let beside = c.order == Order::Beside && !date_lines.is_empty();
    // The text's block: its width and height, and each line's baseline.
    let (inner, block_h) = if beside {
        let date_w: f32 = measured.iter().map(|m| m.0).fold(0.0, f32::max);
        (steady + 8.0 * k + date_w, time_cap)
    } else {
        let date_w: f32 = measured.iter().map(|m| m.0).fold(0.0, f32::max);
        let dates_h: f32 = measured.iter().map(|m| m.1).sum::<f32>()
            + room * 0.6 * (measured.len().saturating_sub(1)) as f32;
        let h = if measured.is_empty() {
            time_cap
        } else {
            time_cap + room + dates_h
        };
        (steady.max(date_w), h)
    };
    let width = (pad * 2.0 + bar_room + inner).ceil();
    let depth = s.depth;
    let top = (depth - block_h) / 2.0;
    // From the outer end: the bar (on the outer side), then the text.
    let text_from = if side == BarSide::Outer {
        pad + bar_room
    } else {
        pad
    };
    if beside {
        let base = top + time_cap;
        let x = pen.place(width, text_from, inner);
        // The time at the outer side, the date after it inwards.
        let (time_x, date_x) = if s.outer_left {
            (x, x + steady + 8.0 * k)
        } else {
            (
                x + inner - time_w,
                x + inner - steady - 8.0 * k - measured[0].0,
            )
        };
        pen.put(&time_line, time_x, base);
        pen.put(&date_lines[0], date_x, base);
    } else {
        // Top to bottom: each line, its width and cap height, and whether
        // it is the time's.
        let dates = date_lines
            .iter()
            .zip(&measured)
            .map(|(l, m)| (l, m.0, m.1, false));
        let time = std::iter::once((&time_line, time_w, time_cap, true));
        let rows: Vec<(&Line, f32, f32, bool)> = if c.order == Order::Above {
            dates.chain(time).collect()
        } else {
            time.chain(dates).collect()
        };
        let mut y = top;
        for (i, &(line, w, cap, is_time)) in rows.iter().enumerate() {
            if i > 0 {
                // The time and the date `spacing` apart; the date's own
                // lines closer.
                y += if is_time || rows[i - 1].3 {
                    room
                } else {
                    room * 0.6
                };
            }
            y += cap;
            // The lines centred on one another in the block.
            let x = pen.place(width, text_from + (inner - w) / 2.0, w);
            pen.put(line, x, y);
        }
    }
    if side != BarSide::Hidden {
        let length = (block_h * f32::from(c.bar_length) / 100.0).min(depth - 8.0 * u);
        let from = if side == BarSide::Outer {
            pad
        } else {
            pad + inner + bar_gap
        };
        let x = pen.place(width, from, bar_w);
        let radius = bar_w / 2.0 * f32::from(c.bar_radius) / 100.0;
        pen.marks.push(Mark::Rect {
            x,
            y: (depth - length) / 2.0,
            w: bar_w,
            h: length,
            radius,
            rgb: pen.accent(),
            alpha: 1.0,
        });
    }
    Drawn {
        width,
        plate: plate(c, s, width, block_h),
        ..Drawn::default()
    }
}

/// One line: the time, AM or PM, a dot of the accent, the date.
fn one_line(pen: &mut Pen, now: &Now) -> Drawn {
    let (c, s, u, k, kd) = (pen.c, pen.s, pen.u, pen.k, pen.kd);
    let tt = Type {
        size: 14.5 * k,
        weight: pen.heavy(700),
        role: Role::Time,
    };
    let dt = Type {
        size: 12.5 * kd,
        weight: pen.lighter(500),
        role: Role::Date,
    };
    let mut time_line = pen.time_line(now, tt);
    // AM and PM as large as the date (0.1.0's).
    for piece in &mut time_line.pieces {
        if piece.1.role == Role::Small {
            piece.1.size = dt.size;
        }
    }
    let date = pen.text(&model::date_text(c, now, &s.words));
    let gap = ((8.0 + (f32::from(c.spacing) - f32::from(model::SPACING)) / 10.0).max(3.0)) * k;
    let (time_w, time_cap) = pen.measure(&time_line);
    let steady = pen.steady_width(now, &time_line, tt);
    let date_w = pen.ink(&date, dt).width;
    let dot = 3.0 * u;
    let dot_room = if date.is_empty() {
        0.0
    } else {
        gap * 2.0 + dot
    };
    let pad = PAD * u;
    let width = (pad * 2.0 + steady + dot_room + date_w).ceil();
    let base = s.depth / 2.0 + time_cap / 2.0;
    // From the outer end: the time, AM or PM, the dot, the date.
    let x = pen.place(width, pad, time_w);
    pen.put(&time_line, x, base);
    if !date.is_empty() {
        let dot_x = pen.place(width, pad + steady + gap, dot);
        pen.marks.push(Mark::Dot {
            cx: dot_x + dot / 2.0,
            cy: s.depth / 2.0,
            r: dot / 2.0,
            rgb: pen.accent(),
            alpha: 1.0,
        });
        let (rgb, alpha) = pen.date_rgb();
        let x = pen.place(width, pad + steady + dot_room, date_w);
        pen.marks.push(Mark::Text {
            text: date,
            x,
            base,
            ty: dt,
            rgb,
            alpha,
        });
    }
    Drawn {
        width,
        plate: plate(c, s, width, time_cap),
        ..Drawn::default()
    }
}

/// The cards' colours: dark on a dark bar, white on a light one (0.1.0's).
fn card_colours(light: bool) -> (Rgb, Rgb) {
    if light {
        ([255, 255, 255], [0xd8, 0xd8, 0xde])
    } else {
        // His flip picture's.
        ([0x17, 0x17, 0x17], [0x02, 0x02, 0x02])
    }
}

/// A card for each part of the time; AM or PM and the date beside them on
/// the apps' side.
fn flip(pen: &mut Pen, now: &Now) -> Drawn {
    let (c, s, u, k, kd) = (pen.c, pen.s, pen.u, pen.k, pen.kd);
    let parts: Vec<String> = model::time_parts(c, now, s.h24)
        .iter()
        .map(|p| pen.text(p))
        .collect();
    // His flip picture: square cards 256 px, 23 apart, corners of 11,
    // figures 193 tall; the cards as tall as 0.1.0's.
    let ch = 34.0 * k;
    let cw = ch;
    let gap = ch * 23.0 / 256.0;
    let probe = Type {
        size: 21.0 * k,
        weight: pen.heavy(700),
        role: Role::Card,
    };
    let probe_cap = pen.ink("0", probe).cap.max(1.0);
    let tt = Type {
        size: probe.size * (ch * 193.0 / 256.0) / probe_cap,
        ..probe
    };
    let st = Type {
        size: 9.5 * kd,
        weight: pen.lighter(500),
        role: Role::Date,
    };
    let date = pen.text(&model::date_text(c, now, &s.words));
    let ampm = model::ampm_text(c, now, s.h24, &s.words);
    let under = match (ampm, date.is_empty()) {
        (Some(a), false) => format!("{a}{}{date}", model::BOTH),
        (Some(a), true) => a.to_owned(),
        (None, _) => date,
    };
    let under_type = match (ampm, c.ampm) {
        (Some(_), AmPm::Same) => Type {
            size: 12.5 * k,
            ..st
        },
        _ => st,
    };
    let cards_w = parts.len() as f32 * cw + (parts.len() as f32 - 1.0) * gap;
    let under_w = pen.ink(&under, under_type).width;
    let pad = PAD * u;
    let side = if under.is_empty() {
        0.0
    } else {
        under_w + 8.0 * k
    };
    let width = (pad * 2.0 + cards_w + side).ceil();
    let top = (s.depth - ch) / 2.0;
    let (fill, seam) = card_colours(s.light);
    let rgb = pen.time_rgb();
    let cards_x = pen.place(width, pad, cards_w);
    // Left to right, the hour first whatever the language.
    let cards = parts
        .into_iter()
        .enumerate()
        .map(|(i, text)| Card {
            x: cards_x + i as f32 * (cw + gap),
            y: top,
            w: cw,
            h: ch,
            radius: ch * 11.0 / 256.0,
            fill,
            seam,
            text,
            ty: tt,
            rgb,
        })
        .collect();
    if !under.is_empty() {
        let cap = pen.ink(&under, under_type).cap;
        let (date_rgb, alpha) = pen.date_rgb();
        let x = pen.place(width, pad + cards_w + 8.0 * k, under_w);
        pen.marks.push(Mark::Text {
            text: under,
            x,
            base: s.depth / 2.0 + cap / 2.0,
            ty: under_type,
            rgb: date_rgb,
            alpha,
        });
    }
    Drawn {
        width,
        plate: plate(c, s, width, ch),
        cards,
        ..Drawn::default()
    }
}

/// Lucent's dial: dark by night (19:00 to 6:00), light by day.
fn dial_colours(now: &Now) -> (Rgb, Rgb) {
    if now.hour < 6 || now.hour >= 19 {
        ([0x1c, 0x1c, 0x22], [255, 255, 255])
    } else {
        ([0xf2, 0xf2, 0xf7], [0x11, 0x11, 0x11])
    }
}

/// A dial as large as the bar's icons, the date beside it on the apps'
/// side.
fn analog(pen: &mut Pen, now: &Now) -> Drawn {
    let (c, s, u, k, kd) = (pen.c, pen.s, pen.u, pen.k, pen.kd);
    let d = f32::from(vanta_core::bar_look::windows::ICON) * k;
    let r = d / 2.0;
    let dt = Type {
        size: 11.0 * kd,
        weight: pen.lighter(500),
        role: Role::Date,
    };
    let date = pen.text(&model::date_text(c, now, &s.words));
    let date_ink = pen.ink(&date, dt);
    let pad = PAD * u;
    let side = if date.is_empty() {
        0.0
    } else {
        date_ink.width + 8.0 * k
    };
    let width = (pad * 2.0 + d + side).ceil();
    let cx = pen.place(width, pad, d) + r;
    let cy = s.depth / 2.0;
    let (face, hands) = dial_colours(now);
    pen.marks.push(Mark::Dot {
        cx,
        cy,
        r: r - 0.5 * u,
        rgb: face,
        alpha: 1.0,
    });
    let minute = now.minute as f32 + now.second as f32 / 60.0;
    let hour = (now.hour % 12) as f32 + minute / 60.0;
    pen.marks.push(Mark::Hand {
        cx,
        cy,
        angle: hour * 30.0,
        length: r * 0.5,
        width: 1.8 * k,
        rgb: hands,
    });
    pen.marks.push(Mark::Hand {
        cx,
        cy,
        angle: minute * 6.0,
        length: r * 0.75,
        width: 1.3 * k,
        rgb: hands,
    });
    if c.seconds {
        pen.marks.push(Mark::Hand {
            cx,
            cy,
            angle: now.second as f32 * 6.0,
            length: r * 0.8,
            width: 0.8 * k,
            rgb: pen.accent(),
        });
    }
    pen.marks.push(Mark::Dot {
        cx,
        cy,
        r: 1.4 * k,
        rgb: pen.accent(),
        alpha: 1.0,
    });
    if !date.is_empty() {
        let (rgb, alpha) = pen.date_rgb();
        let x = pen.place(width, pad + d + 8.0 * k, date_ink.width);
        pen.marks.push(Mark::Text {
            text: date,
            x,
            base: cy + date_ink.cap / 2.0,
            ty: dt,
            rgb,
            alpha,
        });
    }
    Drawn {
        width,
        plate: plate(c, s, width, d),
        ..Drawn::default()
    }
}

/// The plate behind a face `width` wide whose ink is `ink_h` tall: 0.1.0's,
/// 3 DIP in from its ends, the chosen room above and below the ink.
fn plate(c: &Clock, s: &Setting, width: f32, ink_h: f32) -> Option<(f32, f32, f32, f32, f32)> {
    if c.plate == model::Plate::None {
        return None;
    }
    let u = (s.depth / HEIGHT).max(0.1);
    let h = (ink_h + 2.0 * f32::from(c.plate_padding) * u).clamp(24.0 * u, s.depth - 6.0 * u);
    Some((
        3.0 * u,
        (s.depth - h) / 2.0,
        (width - 6.0 * u).max(1.0),
        h,
        f32::from(c.plate_radius) * u,
    ))
}

/// A solid plate's colour: the chosen one, else dark on a dark bar and
/// light on a light one (0.1.0's).
pub fn plate_fill(c: &Clock, light: bool) -> (Rgb, f32) {
    match c.plate_colour {
        Some(rgb) => (rgb, 0.85),
        None if light => ([255, 255, 255], 0.6),
        None => ([0, 0, 0], 0.38),
    }
}

#[cfg(windows)]
pub use draw::{measurer, paint, paint_card_half, Half};

#[cfg(windows)]
mod draw {
    use std::rc::Rc;

    use vanta_core::clock::{Clock, Digits, Font};
    use vanta_ui::layout::Direction;
    use vanta_ui::surface::d2d;
    use vanta_ui::text::{FreeFont, Para, Text, TextLayout};
    use windows::core::Result;
    use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
    use windows::Win32::Graphics::Direct2D::{
        ID2D1DeviceContext, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID, D2D1_ELLIPSE,
        D2D1_LINE_JOIN_ROUND, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    };
    use windows_numerics::Vector2;

    use super::{Card, Drawn, Ink, Mark, Role, Type};
    use crate::home::bar_parts::colour;

    /// The family the clock's text is set in: `None` for the bundled
    /// fonts.
    fn family(c: &Clock, text: &Text) -> Option<String> {
        match &c.font {
            Font::Bundled => None,
            Font::Thmanyah => text.fonts().thmanyah(),
            Font::Installed(name) => text.fonts().find_installed(name),
        }
    }

    /// `text` set as the clock sets it; in the bundled fonts when its own
    /// family cannot set it.
    fn layout(c: &Clock, text: &Text, s: &str, ty: Type, arabic: bool) -> Result<Rc<TextLayout>> {
        let direction = if arabic && ty.role == Role::Date {
            Direction::Rtl
        } else {
            Direction::Ltr
        };
        let para = Para::new(direction).single_line().digits(match c.digits {
            Digits::Latin => vanta_ui::text::Digits::Latin,
            Digits::ArabicIndic => vanta_ui::text::Digits::ArabicIndic,
        });
        let tabular = ty.role == Role::Time;
        let own = family(c, text);
        let font = |family: Option<&str>| {
            let f = FreeFont::new(family, ty.size, ty.weight, tabular);
            if ty.role == Role::Card {
                f.narrow()
            } else {
                f
            }
        };
        match text.free(s, &font(own.as_deref()), para) {
            Ok(l) => Ok(l),
            Err(_) if own.is_some() => text.free(s, &font(None), para),
            Err(e) => Err(e),
        }
    }

    /// A measuring function for [`super::lay`].
    pub fn measurer(c: &Clock, text: Rc<Text>, arabic: bool) -> impl Fn(&str, Type) -> Ink {
        let c = c.clone();
        move |s: &str, ty: Type| match layout(&c, &text, s, ty, arabic) {
            Ok(l) => Ink {
                width: l.size().w,
                cap: l.cap_height(),
            },
            Err(_) => Ink {
                width: s.chars().count() as f32 * ty.size * 0.6,
                cap: ty.size * 0.7,
            },
        }
    }

    fn fill(rgb: [u8; 3], alpha: f32) -> D2D1_COLOR_F {
        d2d(colour(rgb, alpha))
    }

    /// Draws `drawn` (its solid plate too, `plate`: its colour) on `dc`.
    pub fn paint(
        dc: &ID2D1DeviceContext,
        drawn: &Drawn,
        c: &Clock,
        text: &Text,
        arabic: bool,
        plate: Option<([u8; 3], f32)>,
    ) -> Result<()> {
        // SAFETY: Direct2D calls on a context in BeginDraw.
        unsafe {
            if let (Some((x, y, w, h, r)), Some((rgb, alpha))) = (drawn.plate, plate) {
                let brush = dc.CreateSolidColorBrush(&fill(rgb, alpha), None)?;
                dc.FillRoundedRectangle(&rounded(x, y, w, h, r), &brush);
            }
            for card in &drawn.cards {
                paint_card(dc, card, c, text, arabic)?;
            }
            for mark in &drawn.marks {
                match mark {
                    Mark::Text {
                        text: s,
                        x,
                        base,
                        ty,
                        rgb,
                        alpha,
                    } => {
                        let l = layout(c, text, s, *ty, arabic)?;
                        l.draw(dc, *x, base - l.baseline(), colour(*rgb, *alpha))?;
                    }
                    Mark::Rect {
                        x,
                        y,
                        w,
                        h,
                        radius,
                        rgb,
                        alpha,
                    } => {
                        let brush = dc.CreateSolidColorBrush(&fill(*rgb, *alpha), None)?;
                        dc.FillRoundedRectangle(&rounded(*x, *y, *w, *h, *radius), &brush);
                    }
                    Mark::Dot {
                        cx,
                        cy,
                        r,
                        rgb,
                        alpha,
                    } => {
                        let brush = dc.CreateSolidColorBrush(&fill(*rgb, *alpha), None)?;
                        dc.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { X: *cx, Y: *cy },
                                radiusX: *r,
                                radiusY: *r,
                            },
                            &brush,
                        );
                    }
                    Mark::Hand {
                        cx,
                        cy,
                        angle,
                        length,
                        width,
                        rgb,
                    } => {
                        let factory = dc.GetFactory()?;
                        let round = factory.CreateStrokeStyle(
                            &D2D1_STROKE_STYLE_PROPERTIES {
                                startCap: D2D1_CAP_STYLE_ROUND,
                                endCap: D2D1_CAP_STYLE_ROUND,
                                dashCap: D2D1_CAP_STYLE_ROUND,
                                lineJoin: D2D1_LINE_JOIN_ROUND,
                                miterLimit: 4.0,
                                dashStyle: D2D1_DASH_STYLE_SOLID,
                                dashOffset: 0.0,
                            },
                            None,
                        )?;
                        let a = (angle - 90.0).to_radians();
                        let brush = dc.CreateSolidColorBrush(&fill(*rgb, 1.0), None)?;
                        dc.DrawLine(
                            Vector2 { X: *cx, Y: *cy },
                            Vector2 {
                                X: cx + a.cos() * length,
                                Y: cy + a.sin() * length,
                            },
                            &brush,
                            *width,
                            &round,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn rounded(x: f32, y: f32, w: f32, h: f32, r: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: r,
            radiusY: r,
        }
    }

    /// Which half of a card.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Half {
        Top,
        Bottom,
    }

    /// A card whole: its plate, its figures, the seam across.
    fn paint_card(
        dc: &ID2D1DeviceContext,
        card: &Card,
        c: &Clock,
        text: &Text,
        arabic: bool,
    ) -> Result<()> {
        paint_card_half(dc, card, &card.text, None, (0.0, 0.0), c, text, arabic)
    }

    /// `figures` on `card` (a half of it only, with `half`), drawn with
    /// the card's top-left corner at `at` (its own place: `(0, 0)` and the
    /// card's `x`, `y` kept).
    #[allow(clippy::too_many_arguments)]
    pub fn paint_card_half(
        dc: &ID2D1DeviceContext,
        card: &Card,
        figures: &str,
        half: Option<Half>,
        at: (f32, f32),
        c: &Clock,
        text: &Text,
        arabic: bool,
    ) -> Result<()> {
        let (ox, oy) = if half.is_some() {
            (at.0 - card.x, at.1 - card.y)
        } else {
            (0.0, 0.0)
        };
        let mid = card.y + card.h / 2.0;
        // SAFETY: Direct2D calls on a context in BeginDraw; the clip is
        // pushed and popped here.
        unsafe {
            let clip = half.map(|h| match h {
                Half::Top => D2D_RECT_F {
                    left: card.x + ox,
                    top: card.y + oy,
                    right: card.x + card.w + ox,
                    bottom: mid + oy,
                },
                Half::Bottom => D2D_RECT_F {
                    left: card.x + ox,
                    top: mid + oy,
                    right: card.x + card.w + ox,
                    bottom: card.y + card.h + oy,
                },
            });
            if let Some(r) = clip {
                dc.PushAxisAlignedClip(
                    &r,
                    windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            let brush = dc.CreateSolidColorBrush(&fill(card.fill, 1.0), None)?;
            dc.FillRoundedRectangle(
                &rounded(card.x + ox, card.y + oy, card.w, card.h, card.radius),
                &brush,
            );
            let l = layout(c, text, figures, card.ty, arabic)?;
            let size = l.size();
            let base = mid + l.cap_height() / 2.0;
            l.draw(
                dc,
                card.x + ox + (card.w - size.w) / 2.0,
                base + oy - l.baseline(),
                colour(card.rgb, 1.0),
            )?;
            // His flip picture: the lower half 7 % dimmer.
            let shade = dc.CreateSolidColorBrush(&fill(card.fill, 0.07), None)?;
            dc.FillRectangle(
                &D2D_RECT_F {
                    left: card.x + ox,
                    top: mid + oy,
                    right: card.x + card.w + ox,
                    bottom: card.y + card.h + oy,
                },
                &shade,
            );
            let seam = dc.CreateSolidColorBrush(&fill(card.seam, 1.0), None)?;
            // His flip picture: 2 px on a 256-px card; a pixel at least.
            let (mut dpi, mut _y) = (96.0, 96.0);
            dc.GetDpi(&mut dpi, &mut _y);
            let line = (card.h * 2.0 / 256.0).max(96.0 / dpi.max(1.0));
            dc.FillRectangle(
                &D2D_RECT_F {
                    left: card.x + ox,
                    top: mid - line / 2.0 + oy,
                    right: card.x + card.w + ox,
                    bottom: mid + line / 2.0 + oy,
                },
                &seam,
            );
            if clip.is_some() {
                dc.PopAxisAlignedClip();
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_core::clock::{Calendar, DateForm, Hours};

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
            hijri_months: ["M"; 12],
            am: "AM",
            pm: "PM",
            presets: ["dddd, d MMMM", "d MMMM", "d/M/yyyy"],
            short_names: true,
        }
    }

    fn now() -> Now {
        Now {
            hour: 17,
            minute: 23,
            second: 0,
            weekday: 5,
            day: 5,
            month: 12,
            year: 2026,
            hijri: None,
        }
    }

    /// Every character 0.6 of the size wide; capitals 0.7 of it.
    fn measure(text: &str, ty: Type) -> Ink {
        Ink {
            width: text.chars().count() as f32 * ty.size * 0.6,
            cap: ty.size * 0.7,
        }
    }

    fn setting(outer_left: bool, h24: bool) -> Setting<'static> {
        Setting {
            depth: 48.0,
            arabic: false,
            outer_left,
            light: false,
            h24,
            words: words(),
            ink: [255, 255, 255],
            accent: [124, 108, 255],
            measure: &measure,
        }
    }

    fn texts(d: &Drawn) -> Vec<(String, f32, f32)> {
        d.marks
            .iter()
            .filter_map(|m| match m {
                Mark::Text { text, x, base, .. } => Some((text.clone(), *x, *base)),
                _ => None,
            })
            .collect()
    }

    fn bar(d: &Drawn) -> Option<(f32, f32, f32, f32)> {
        d.marks.iter().find_map(|m| match m {
            Mark::Rect { x, y, w, h, .. } => Some((*x, *y, *w, *h)),
            _ => None,
        })
    }

    #[test]
    fn large_puts_the_date_under_the_time_and_the_bar_at_the_screens_edge() {
        let c = Clock::default();
        let d = lay(&c, &now(), &setting(false, true));
        let t = texts(&d);
        assert_eq!(t[0].0, "17:23");
        assert_eq!(t[1].0, "Saturday, 5 December");
        assert!(t[1].2 > t[0].2, "the date under the time: {t:?}");
        let (x, y, w, h) = bar(&d).expect("a bar");
        // At the right end (the screen's edge on the right), 10 DIP in.
        assert!(
            (d.width - (x + w) - PAD).abs() < 0.01,
            "{x} {w} {}",
            d.width
        );
        assert!(
            t.iter().all(|(_, tx, _)| *tx < x),
            "the text inside the bar"
        );
        // As tall as the text: from the time's top to the date's baseline.
        let top = t[0].2 - 26.0 * 0.7;
        assert!((y - top).abs() < 0.01 && (y + h - t[1].2).abs() < 0.01);
        assert_eq!(d.height, 48.0);
        // The screen's edge on the left: the bar on the left.
        let d = lay(&c, &now(), &setting(true, true));
        let (x, ..) = bar(&d).expect("a bar");
        assert!((x - PAD).abs() < 0.01);
    }

    #[test]
    fn the_bar_goes_to_the_apps_side_or_away_and_the_date_above_or_beside() {
        let inner = Clock {
            bar: BarSide::Inner,
            ..Clock::default()
        };
        let d = lay(&inner, &now(), &setting(false, true));
        let (x, ..) = bar(&d).expect("a bar");
        assert!((x - PAD).abs() < 0.01, "the bar on the apps' side (left)");
        let none = Clock {
            bar: BarSide::Hidden,
            ..Clock::default()
        };
        assert!(bar(&lay(&none, &now(), &setting(false, true))).is_none());
        let above = Clock {
            order: Order::Above,
            ..Clock::default()
        };
        let t = texts(&lay(&above, &now(), &setting(false, true)));
        assert_eq!(t[0].0, "Saturday, 5 December");
        assert!(t[0].2 < t[1].2, "the date over the time: {t:?}");
        let beside = Clock {
            order: Order::Beside,
            ..Clock::default()
        };
        let t = texts(&lay(&beside, &now(), &setting(false, true)));
        assert_eq!(t[0].2, t[1].2, "one baseline: {t:?}");
        // Stacked beside the time: the whole date, not the weekday alone.
        let stacked = Clock {
            face: Face::Stacked,
            order: Order::Beside,
            ..Clock::default()
        };
        let t = texts(&lay(&stacked, &now(), &setting(false, true)));
        assert!(t.iter().any(|(s, ..)| s == "Saturday, 5 December"), "{t:?}");
    }

    /// What each number and colour of the editor changes in the drawing,
    /// beside the same clock with the first values.
    #[test]
    fn every_number_of_the_editor_is_in_the_drawing() {
        let plain = Clock {
            plate: model::Plate::Glass(vanta_core::bar_look::Glass::Solid),
            ..Clock::default()
        };
        let draw = |c: &Clock| lay(c, &now(), &setting(false, true));
        let sizes = |d: &Drawn| -> Vec<f32> {
            let size = |m: &Mark| match m {
                Mark::Text { ty, .. } => Some(ty.size),
                _ => None,
            };
            d.marks.iter().filter_map(size).collect()
        };
        let round = |d: &Drawn| {
            let rounded = |m: &Mark| match m {
                Mark::Rect { radius, .. } => Some(*radius),
                _ => None,
            };
            d.marks.iter().find_map(rounded).expect("a bar")
        };
        let first = draw(&plain);
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        let (was, text) = (sizes(&first), texts(&first));

        let bigger = draw(&Clock {
            size: 150,
            ..plain.clone()
        });
        assert!(
            near(sizes(&bigger)[0], was[0] * 1.5),
            "{:?}",
            sizes(&bigger)
        );
        assert!(bigger.width > first.width);
        let date = draw(&Clock {
            date_size: 80,
            ..plain.clone()
        });
        assert!(near(sizes(&date)[0], was[0]) && near(sizes(&date)[1], was[1] * 0.8));

        // 2 DIP more between the time's foot and the date's.
        let spaced = draw(&Clock {
            spacing: plain.spacing + 20,
            ..plain.clone()
        });
        let apart = |t: &[(String, f32, f32)]| t[1].2 - t[0].2;
        assert!(near(apart(&texts(&spaced)), apart(&text) + 2.0));

        let (_, _, w, h) = bar(&first).expect("a bar");
        let thick = draw(&Clock {
            bar_width: plain.bar_width + 2,
            ..plain.clone()
        });
        assert!(near(bar(&thick).expect("a bar").2, w + 2.0));
        let short = draw(&Clock {
            bar_length: 50,
            ..plain.clone()
        });
        let (_, y, _, half) = bar(&short).expect("a bar");
        assert!(near(half, h / 2.0) && near(y, (first.height - half) / 2.0));
        let square = draw(&Clock {
            bar_radius: 0,
            ..plain.clone()
        });
        let pill = draw(&Clock {
            bar_radius: 100,
            ..plain.clone()
        });
        assert!(near(round(&square), 0.0) && near(round(&pill), w / 2.0));

        // From no room at all: the first room fills the bar already.
        let tight = draw(&Clock {
            plate_padding: 0,
            ..plain.clone()
        });
        let tall = tight.plate.expect("a plate").3;
        let r = first.plate.expect("a plate").4;
        let roomy = draw(&Clock {
            plate_padding: 2,
            ..plain.clone()
        });
        assert!(near(roomy.plate.expect("a plate").3, tall + 4.0));
        let sharp = draw(&Clock {
            plate_radius: 0,
            ..plain.clone()
        });
        assert!(near(sharp.plate.expect("a plate").4, 0.0) && r > 0.0);
        assert!(draw(&Clock {
            plate: model::Plate::None,
            ..plain.clone()
        })
        .plate
        .is_none());
        let red = Clock {
            plate_colour: Some([200, 30, 40]),
            ..plain.clone()
        };
        assert_eq!(plate_fill(&red, true).0, [200, 30, 40]);
        assert_ne!(plate_fill(&plain, true), plate_fill(&plain, false));
    }

    #[test]
    fn the_face_keeps_its_width_as_the_minutes_pass() {
        let c = Clock::default();
        let one = lay(
            &c,
            &Now {
                minute: 11,
                ..now()
            },
            &setting(false, true),
        )
        .width;
        let two = lay(
            &c,
            &Now {
                minute: 58,
                ..now()
            },
            &setting(false, true),
        )
        .width;
        assert_eq!(one, two);
    }

    #[test]
    fn am_and_pm_follow_the_figures_and_lead_them_in_arabic() {
        let c = Clock {
            hours: Hours::H12,
            ..Clock::default()
        };
        let t = texts(&lay(&c, &now(), &setting(false, false)));
        assert_eq!((t[0].0.as_str(), t[1].0.as_str()), ("5:23", "PM"));
        assert!(t[1].1 > t[0].1);
        let arabic = Setting {
            arabic: true,
            ..setting(false, false)
        };
        let t = texts(&lay(&c, &now(), &arabic));
        assert_eq!((t[0].0.as_str(), t[1].0.as_str()), ("PM", "5:23"));
        assert!(t[0].1 < t[1].1);
    }

    #[test]
    fn flip_has_a_card_a_part_and_its_words_beside() {
        let c = Clock {
            face: Face::Flip,
            seconds: true,
            ..Clock::default()
        };
        let d = lay(&c, &now(), &setting(false, true));
        let figures: Vec<&str> = d.cards.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(figures, ["17", "23", "00"]);
        assert!(d.cards.windows(2).all(|w| w[0].x < w[1].x), "hour first");
        let t = texts(&d);
        assert_eq!(t[0].0, "Saturday, 5 December");
        assert!(t[0].1 < d.cards[0].x, "the date on the apps' side");
    }

    #[test]
    fn stacked_minimal_and_analog_have_their_own_lines() {
        let stacked = Clock {
            face: Face::Stacked,
            ..Clock::default()
        };
        let t = texts(&lay(&stacked, &now(), &setting(false, true)));
        let lines: Vec<&str> = t.iter().map(|t| t.0.as_str()).collect();
        assert_eq!(lines, ["17:23", "Saturday", "5 December"]);
        assert!(t[0].2 < t[1].2 && t[1].2 < t[2].2);
        let minimal = Clock {
            face: Face::Minimal,
            ..Clock::default()
        };
        let d = lay(&minimal, &now(), &setting(false, true));
        assert_eq!(texts(&d).len(), 1);
        assert!(bar(&d).is_none());
        let analog = Clock {
            face: Face::Analog,
            date: DateForm::Short,
            ..Clock::default()
        };
        let d = lay(&analog, &now(), &setting(false, true));
        let hands: Vec<f32> = d
            .marks
            .iter()
            .filter_map(|m| match m {
                Mark::Hand { angle, .. } => Some(*angle),
                _ => None,
            })
            .collect();
        // 17:23: the hour hand past five, the minute hand at 23.
        assert_eq!(hands.len(), 2);
        assert!((hands[0] - (5.0 + 23.0 / 60.0) * 30.0).abs() < 0.01);
        assert!((hands[1] - 23.0 * 6.0).abs() < 0.01);
        assert_eq!(texts(&d)[0].0, "5 December");
    }

    #[test]
    fn arabic_indic_digits_and_a_plate_when_chosen() {
        let c = Clock {
            digits: Digits::ArabicIndic,
            calendar: Calendar::Gregorian,
            plate: model::Plate::Glass(vanta_core::bar_look::Glass::Solid),
            ..Clock::default()
        };
        let d = lay(&c, &now(), &setting(false, true));
        let t = texts(&d);
        assert_eq!(t[0].0, "١٧:٢٣");
        assert_eq!(t[1].0, "Saturday, ٥ December");
        let (x, y, w, h, r) = d.plate.expect("a plate");
        assert_eq!((x, r), (3.0, 8.0));
        assert!((x + w - (d.width - 3.0)).abs() < 0.01);
        assert!(y > 0.0 && y + h < 48.0);
        assert!(lay(&Clock::default(), &now(), &setting(false, true))
            .plate
            .is_none());
    }

    #[test]
    fn every_length_follows_the_bars_depth() {
        let c = Clock::default();
        let small = lay(&c, &now(), &setting(false, true));
        let deep = Setting {
            depth: 96.0,
            ..setting(false, true)
        };
        let large = lay(&c, &now(), &deep);
        assert!((large.width - small.width * 2.0).abs() <= 2.0);
        assert_eq!(large.height, 96.0);
    }
}
