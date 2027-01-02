//! Icons (`02` §6): one family, Lucide, carried inside the toolkit as the
//! drawing data of its released files (`icons/lucide/`, unchanged), drawn
//! with Direct2D in a 20-DIP box with a 1.5-DIP stroke and round caps and
//! joins.
//!
//! - [`Icon`]: the icons carried. Those that point a way are mirrored in a
//!   right-to-left layout (`01` §3).
//! - [`Outline`]: an icon's figures, read from its file once: lines and
//!   cubic Bézier curves in Lucide's 24-unit box (its arcs and quadratic
//!   curves become cubics).
//! - [`Outline::matched`]: two outlines made of as many figures and curves
//!   as each other, so that one turns into the other point by point (the
//!   morph of `micro`).
//! - [`draw`]: an icon into a Direct2D context. Its geometry is made once
//!   for each Direct2D factory and kept.
//! - [`composition_path`]: an outline as a composition path, for shapes the
//!   compositor draws and animates.
//!
//! An icon is added by copying its file from a Lucide release into
//! `icons/lucide/` and naming it in the list below.
//!
//! `#![allow(unsafe_code)]`: Direct2D calls.
#![allow(unsafe_code)]

use std::sync::OnceLock;

/// Lucide's box: its files draw in 24 × 24 units, y down.
pub const LUCIDE_BOX: f32 = 24.0;

/// A point in Lucide's box.
pub type Point = [f32; 2];

macro_rules! icons {
    ($($(#[doc = $doc:literal])* $name:ident = $file:literal $(, $mirrored:ident)?;)*) => {
        /// An icon carried inside the toolkit.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum Icon {
            $($(#[doc = $doc])* $name,)*
        }

        impl Icon {
            /// Every icon carried, in the order of its file's name.
            pub const ALL: &'static [Icon] = &[$(Icon::$name,)*];

            /// Its name in Lucide (its file's name).
            pub fn name(self) -> &'static str {
                match self {
                    $(Icon::$name => $file,)*
                }
            }

            /// It points a way, so it is mirrored right to left.
            pub fn mirrored(self) -> bool {
                match self {
                    $(Icon::$name => icons!(@mirrored $($mirrored)?),)*
                }
            }

            /// Its file's drawing, as released.
            pub fn svg(self) -> &'static str {
                match self {
                    $(Icon::$name => include_str!(concat!("../icons/lucide/", $file, ".svg")),)*
                }
            }
        }
    };
    (@mirrored mirrored) => { true };
    (@mirrored) => { false };
}

icons! {
    ArrowRight = "arrow-right", mirrored;
    ArrowUpToLine = "arrow-up-to-line";
    AudioLines = "audio-lines";
    AudioWaveform = "audio-waveform";
    Ban = "ban";
    Battery = "battery";
    BatteryCharging = "battery-charging";
    BatteryFull = "battery-full";
    BatteryLow = "battery-low";
    BatteryMedium = "battery-medium";
    Bell = "bell";
    BellOff = "bell-off";
    Bluetooth = "bluetooth";
    BrushCleaning = "brush-cleaning";
    Camera = "camera";
    Check = "check";
    ChevronDown = "chevron-down";
    ChevronLeft = "chevron-left", mirrored;
    ChevronRight = "chevron-right", mirrored;
    ChevronUp = "chevron-up";
    Circle = "circle";
    CircleCheck = "circle-check";
    CircleExclamationPoint = "circle-exclamation-point";
    Copy = "copy";
    Cpu = "cpu";
    Disc3 = "disc-3";
    DoorOpen = "door-open";
    EighthNotes = "eighth-notes";
    Ellipsis = "ellipsis";
    EthernetPort = "ethernet-port";
    ExternalLink = "external-link";
    FastForward = "fast-forward";
    Folder = "folder";
    Gamepad2 = "gamepad-2";
    Gauge = "gauge";
    Globe = "globe";
    GlobeOff = "globe-off";
    Gpu = "gpu";
    GripVertical = "grip-vertical";
    HeadphoneOff = "headphone-off";
    Headphones = "headphones";
    HeartPulse = "heart-pulse";
    Info = "info";
    Keyboard = "keyboard";
    LayoutDashboard = "layout-dashboard";
    LayoutGrid = "layout-grid";
    Lock = "lock";
    LockOpen = "lock-open";
    Mail = "mail";
    MemoryStick = "memory-stick";
    MessageCircle = "message-circle";
    Mic = "mic";
    MicOff = "mic-off";
    Minus = "minus";
    Monitor = "monitor";
    Mouse = "mouse";
    Palette = "palette";
    PanelLeft = "panel-left", mirrored;
    PanelTop = "panel-top";
    Pause = "pause";
    PhoneOff = "phone-off";
    Pin = "pin";
    PinOff = "pin-off";
    Pipette = "pipette";
    Plane = "plane";
    Play = "play";
    Plus = "plus";
    Rewind = "rewind";
    RotateCcw = "rotate-ccw";
    RotateCcwClock = "rotate-ccw-clock";
    Scissors = "scissors";
    Search = "search";
    Settings = "settings";
    SkipBack = "skip-back";
    SkipForward = "skip-forward";
    SlidersVertical = "sliders-vertical";
    Sparkles = "sparkles";
    Speech = "speech";
    Square = "square";
    SquareStack = "square-stack";
    Star = "star";
    Sun = "sun";
    Trash = "trash";
    TriangleExclamationPoint = "triangle-exclamation-point";
    Video = "video";
    Volume = "volume";
    Volume1 = "volume-1";
    Volume2 = "volume-2";
    VolumeX = "volume-x";
    Wifi = "wifi";
    WifiHigh = "wifi-high";
    WifiLow = "wifi-low";
    WifiZero = "wifi-zero";
    Wind = "wind";
    Wrench = "wrench";
    X = "x";
    Zap = "zap";
}

impl Icon {
    /// Its figures, read from its file the first time any icon is asked
    /// for.
    pub fn outline(self) -> &'static Outline {
        static ALL: OnceLock<Vec<Outline>> = OnceLock::new();
        let all = ALL.get_or_init(|| {
            Icon::ALL
                .iter()
                .map(|i| Outline::from_svg(i.svg()).unwrap_or_default())
                .collect()
        });
        &all[self as usize]
    }
}

/// A piece of a figure, from where the piece before it ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Line(Point),
    /// A cubic Bézier curve: its two control points and its end.
    Cubic(Point, Point, Point),
}

impl Segment {
    pub fn end(self) -> Point {
        match self {
            Segment::Line(p) | Segment::Cubic(_, _, p) => p,
        }
    }

    /// The same piece as a cubic curve, from `from`.
    fn cubic(self, from: Point) -> [Point; 3] {
        match self {
            Segment::Line(p) => [lerp(from, p, 1.0 / 3.0), lerp(from, p, 2.0 / 3.0), p],
            Segment::Cubic(a, b, p) => [a, b, p],
        }
    }
}

/// One stroke: from its start through its segments.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub start: Point,
    pub segments: Vec<Segment>,
    /// Its end joins its start.
    pub closed: bool,
    /// Filled as well as stroked.
    pub filled: bool,
}

/// What an icon draws: its figures, each stroked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outline {
    pub figures: Vec<Figure>,
}

impl Outline {
    /// The figures of a Lucide file: its `path`, `circle`, `ellipse`,
    /// `rect`, `line`, `polyline` and `polygon` elements, as SVG 2 defines
    /// them.
    pub fn from_svg(svg: &str) -> Result<Self, String> {
        let mut figures = Vec::new();
        let mut rest = svg;
        while let Some(at) = rest.find('<') {
            rest = &rest[at + 1..];
            let end = rest.find('>').ok_or("an element is not closed")?;
            let element = &rest[..end];
            rest = &rest[end + 1..];
            let name_end = element
                .find(|c: char| c.is_whitespace() || c == '/')
                .unwrap_or(element.len());
            let name = &element[..name_end];
            if !matches!(
                name,
                "path" | "circle" | "ellipse" | "rect" | "line" | "polyline" | "polygon"
            ) {
                continue;
            }
            let attrs = attributes(&element[name_end..])?;
            let get = |key: &str| attrs.iter().find(|(k, _)| *k == key).map(|&(_, v)| v);
            let num = |key: &str| -> Result<f32, String> {
                get(key).map_or(Ok(0.0), |v| {
                    v.trim()
                        .parse::<f32>()
                        .map_err(|_| format!("{name} {key}: {v}"))
                })
            };
            let mut b = Builder {
                filled: get("fill").is_some_and(|f| f != "none"),
                ..Builder::default()
            };
            match name {
                "path" => path(get("d").unwrap_or(""), &mut b)?,
                "circle" => {
                    let r = num("r")?;
                    ellipse(&mut b, num("cx")?, num("cy")?, r, r);
                }
                "ellipse" => ellipse(&mut b, num("cx")?, num("cy")?, num("rx")?, num("ry")?),
                "rect" => {
                    let (x, y, w, h) = (num("x")?, num("y")?, num("width")?, num("height")?);
                    let (rx, ry) = match (get("rx"), get("ry")) {
                        (None, None) => (0.0, 0.0),
                        (Some(_), None) => (num("rx")?, num("rx")?),
                        (None, Some(_)) => (num("ry")?, num("ry")?),
                        (Some(_), Some(_)) => (num("rx")?, num("ry")?),
                    };
                    rect(&mut b, x, y, w, h, rx.min(w / 2.0), ry.min(h / 2.0));
                }
                "line" => {
                    b.move_to([num("x1")?, num("y1")?]);
                    b.line_to([num("x2")?, num("y2")?]);
                }
                _ => {
                    let values = numbers(get("points").unwrap_or(""))?;
                    for (i, p) in values.as_chunks::<2>().0.iter().enumerate() {
                        if i == 0 {
                            b.move_to([p[0], p[1]]);
                        } else {
                            b.line_to([p[0], p[1]]);
                        }
                    }
                    if name == "polygon" {
                        b.close();
                    }
                }
            }
            figures.extend(b.finish());
        }
        Ok(Self { figures })
    }

    /// Its figures as cubic curves only, every figure open (a closed one
    /// ends with a curve back to its start). Drawn with round caps and
    /// joins it looks the same.
    fn cubics(&self) -> Vec<Curves> {
        self.figures
            .iter()
            .map(|f| {
                let mut at = f.start;
                let mut curves: Vec<[Point; 3]> = f
                    .segments
                    .iter()
                    .map(|s| {
                        let c = s.cubic(at);
                        at = s.end();
                        c
                    })
                    .collect();
                if f.closed && at != f.start {
                    curves.push(Segment::Line(f.start).cubic(at));
                }
                Curves {
                    start: f.start,
                    curves,
                    closed: f.closed,
                }
            })
            .collect()
    }

    /// `self` and `other` made of as many figures and curves as each other,
    /// both looking as they did, so that each point of one has a point of
    /// the other to travel to:
    ///
    /// - figures are paired nearest first (by their middles); one left over
    ///   is paired with a figure of no length on the nearest point of the
    ///   other outline, hidden under its stroke;
    /// - a figure with fewer curves has its longest curves cut in two until
    ///   the pair have as many;
    /// - a closed figure starts where it travels least, either way round.
    pub fn matched(&self, other: &Outline) -> (Outline, Outline) {
        let (a, b) = (self.cubics(), other.cubics());
        let middles = |c: &[Curves]| c.iter().map(Curves::middle).collect::<Vec<_>>();
        let (ma, mb) = (middles(&a), middles(&b));
        let mut costs: Vec<(f32, usize, usize)> = Vec::new();
        for (i, p) in ma.iter().enumerate() {
            for (j, q) in mb.iter().enumerate() {
                costs.push((distance2(*p, *q), i, j));
            }
        }
        costs.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut pairs: Vec<(Option<usize>, Option<usize>)> = Vec::new();
        let (mut used_a, mut used_b) = (vec![false; a.len()], vec![false; b.len()]);
        for (_, i, j) in costs {
            if !used_a[i] && !used_b[j] {
                used_a[i] = true;
                used_b[j] = true;
                pairs.push((Some(i), Some(j)));
            }
        }
        pairs.extend(
            (0..a.len())
                .filter(|&i| !used_a[i])
                .map(|i| (Some(i), None)),
        );
        pairs.extend(
            (0..b.len())
                .filter(|&j| !used_b[j])
                .map(|j| (None, Some(j))),
        );
        // In the order of the first outline's figures, then the second's.
        pairs.sort_by_key(|&(i, j)| (i.is_none(), i, j));

        let (mut out_a, mut out_b) = (Vec::new(), Vec::new());
        for (i, j) in pairs {
            let (fa, fb) = match (i, j) {
                (Some(i), Some(j)) => {
                    let (mut fa, mut fb) = (a[i].clone(), b[j].clone());
                    let n = fa.curves.len().max(fb.curves.len()).max(1);
                    fa.split_to(n);
                    fb.split_to(n);
                    fb.align_to(&mut fa);
                    (fa, fb)
                }
                (Some(i), None) => {
                    let fa = a[i].clone();
                    let point = nearest(&b, ma[i]).unwrap_or(ma[i]);
                    let fb = Curves::point(point, fa.curves.len());
                    (fa, fb)
                }
                (None, Some(j)) => {
                    let fb = b[j].clone();
                    let point = nearest(&a, mb[j]).unwrap_or(mb[j]);
                    let fa = Curves::point(point, fb.curves.len());
                    (fa, fb)
                }
                (None, None) => continue,
            };
            out_a.push(fa.figure());
            out_b.push(fb.figure());
        }
        (Outline { figures: out_a }, Outline { figures: out_b })
    }

    /// The outline `t` of the way from `self` to `other` (0: `self`), two
    /// outlines made alike by [`Outline::matched`].
    pub fn mix(&self, other: &Outline, t: f32) -> Outline {
        let figures = self
            .figures
            .iter()
            .zip(&other.figures)
            .map(|(a, b)| Figure {
                start: lerp(a.start, b.start, t),
                segments: a
                    .segments
                    .iter()
                    .zip(&b.segments)
                    .map(|(s, r)| match (*s, *r) {
                        (Segment::Cubic(a1, a2, a3), Segment::Cubic(b1, b2, b3)) => {
                            Segment::Cubic(lerp(a1, b1, t), lerp(a2, b2, t), lerp(a3, b3, t))
                        }
                        (s, r) => Segment::Line(lerp(s.end(), r.end(), t)),
                    })
                    .collect(),
                closed: a.closed && b.closed,
                filled: a.filled && b.filled,
            })
            .collect();
        Outline { figures }
    }

    /// The smallest box holding every point of it (control points too):
    /// left, top, right, bottom.
    pub fn bounds(&self) -> [f32; 4] {
        let mut r = [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ];
        let mut add = |p: Point| {
            r = [
                r[0].min(p[0]),
                r[1].min(p[1]),
                r[2].max(p[0]),
                r[3].max(p[1]),
            ];
        };
        for f in &self.figures {
            add(f.start);
            for s in &f.segments {
                match *s {
                    Segment::Line(p) => add(p),
                    Segment::Cubic(a, b, p) => {
                        add(a);
                        add(b);
                        add(p);
                    }
                }
            }
        }
        r
    }

    /// How many curves it is made of, all figures together.
    pub fn segments(&self) -> usize {
        self.figures.iter().map(|f| f.segments.len()).sum()
    }
}

/// A figure as cubic curves, while two outlines are matched.
#[derive(Clone, Debug)]
struct Curves {
    start: Point,
    curves: Vec<[Point; 3]>,
    closed: bool,
}

impl Curves {
    /// `n` curves of no length at `p`.
    fn point(p: Point, n: usize) -> Self {
        Self {
            start: p,
            curves: vec![[p, p, p]; n.max(1)],
            closed: false,
        }
    }

    /// Where it is on average, by its curves' ends and middles.
    fn middle(&self) -> Point {
        let mut sum = self.start;
        let mut n = 1.0;
        let mut at = self.start;
        for c in &self.curves {
            let m = cubic_at(at, c, 0.5);
            sum = [sum[0] + m[0] + c[2][0], sum[1] + m[1] + c[2][1]];
            n += 2.0;
            at = c[2];
        }
        [sum[0] / n, sum[1] / n]
    }

    /// Cuts its longest curves in two until it has `n`.
    fn split_to(&mut self, n: usize) {
        if self.curves.is_empty() {
            self.curves.push([self.start; 3]);
        }
        while self.curves.len() < n {
            let mut at = self.start;
            let mut longest = (0, -1.0);
            for (i, c) in self.curves.iter().enumerate() {
                let length = polygon_length(at, c);
                if length > longest.1 {
                    longest = (i, length);
                }
                at = c[2];
            }
            let i = longest.0;
            let from = if i == 0 {
                self.start
            } else {
                self.curves[i - 1][2]
            };
            let (first, second) = split(from, &self.curves[i]);
            self.curves[i] = first;
            self.curves.insert(i + 1, second);
        }
    }

    /// The same figure drawn the other way.
    fn reversed(&self) -> Self {
        let mut points = vec![self.start];
        points.extend(self.curves.iter().map(|c| c[2]));
        let curves = self
            .curves
            .iter()
            .enumerate()
            .rev()
            .map(|(i, c)| [c[1], c[0], points[i]])
            .collect();
        Self {
            start: *points.last().unwrap_or(&self.start),
            curves,
            closed: self.closed,
        }
    }

    /// The same closed figure started at its `k`th curve.
    fn rotated(&self, k: usize) -> Self {
        let n = self.curves.len();
        let start = if k == 0 {
            self.start
        } else {
            self.curves[k - 1][2]
        };
        Self {
            start,
            curves: (0..n).map(|i| self.curves[(k + i) % n]).collect(),
            closed: self.closed,
        }
    }

    /// How far its points are from `other`'s, squared and summed.
    fn travel(&self, other: &Curves) -> f32 {
        distance2(self.start, other.start)
            + self
                .curves
                .iter()
                .zip(&other.curves)
                .map(|(a, b)| distance2(a[2], b[2]) + distance2(a[0], b[0]) + distance2(a[1], b[1]))
                .sum::<f32>()
    }

    /// Turns `other` (as many curves as this) the way round, and when it
    /// is closed starts it where it travels least to this.
    fn align_to(&self, other: &mut Curves) {
        let mut best = (other.travel(self), other.clone());
        let forward = other.clone();
        for candidate in [forward.clone(), forward.reversed()] {
            let turns = if candidate.closed {
                candidate.curves.len()
            } else {
                1
            };
            for k in 0..turns {
                let c = candidate.rotated(k);
                let travel = c.travel(self);
                if travel < best.0 {
                    best = (travel, c);
                }
            }
        }
        *other = best.1;
    }

    fn figure(self) -> Figure {
        Figure {
            start: self.start,
            segments: self
                .curves
                .into_iter()
                .map(|c| Segment::Cubic(c[0], c[1], c[2]))
                .collect(),
            closed: false,
            filled: false,
        }
    }
}

/// The point of `curves` (their ends and middles) nearest to `p`.
fn nearest(curves: &[Curves], p: Point) -> Option<Point> {
    let mut best: Option<(f32, Point)> = None;
    for f in curves {
        let mut at = f.start;
        for c in &f.curves {
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let q = cubic_at(at, c, t);
                let d = distance2(p, q);
                if best.is_none_or(|(b, _)| d < b) {
                    best = Some((d, q));
                }
            }
            at = c[2];
        }
    }
    best.map(|(_, q)| q)
}

/// `t` of the way from `a` to `b`: exactly `a` at 0 and `b` at 1.
fn lerp(a: Point, b: Point, t: f32) -> Point {
    [a[0] * (1.0 - t) + b[0] * t, a[1] * (1.0 - t) + b[1] * t]
}

fn distance2(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)
}

fn cubic_at(from: Point, c: &[Point; 3], t: f32) -> Point {
    let s = 1.0 - t;
    let w = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
    let points = [from, c[0], c[1], c[2]];
    let mut out = [0.0, 0.0];
    for (p, w) in points.iter().zip(w) {
        out[0] += p[0] * w;
        out[1] += p[1] * w;
    }
    out
}

/// A curve cut in two at its middle (de Casteljau).
fn split(from: Point, c: &[Point; 3]) -> ([Point; 3], [Point; 3]) {
    let ab = lerp(from, c[0], 0.5);
    let bc = lerp(c[0], c[1], 0.5);
    let cd = lerp(c[1], c[2], 0.5);
    let abc = lerp(ab, bc, 0.5);
    let bcd = lerp(bc, cd, 0.5);
    let middle = lerp(abc, bcd, 0.5);
    ([ab, abc, middle], [bcd, cd, c[2]])
}

/// The length of a curve's control polygon.
fn polygon_length(from: Point, c: &[Point; 3]) -> f32 {
    let d = |a: Point, b: Point| distance2(a, b).sqrt();
    d(from, c[0]) + d(c[0], c[1]) + d(c[1], c[2])
}

/// An element's attributes: (name, value) in order.
fn attributes(s: &str) -> Result<Vec<(&str, &str)>, String> {
    let mut out = Vec::new();
    let mut rest = s;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() || rest.starts_with('/') {
            return Ok(out);
        }
        let eq = rest
            .find('=')
            .ok_or_else(|| format!("an attribute with no value: {rest}"))?;
        let name = rest[..eq].trim();
        rest = rest[eq + 1..].trim_start();
        let quote = rest
            .chars()
            .next()
            .filter(|&c| c == '"' || c == '\'')
            .ok_or_else(|| format!("{name} is not quoted"))?;
        let value_end = rest[1..]
            .find(quote)
            .ok_or_else(|| format!("{name} is not closed"))?;
        out.push((name, &rest[1..1 + value_end]));
        rest = &rest[value_end + 2..];
    }
}

/// The numbers in a list such as `points` or a path's data.
fn numbers(s: &str) -> Result<Vec<f32>, String> {
    let mut r = Reader::new(s);
    let mut out = Vec::new();
    while r.at_number() {
        out.push(r.number()?);
    }
    Ok(out)
}

/// Reads a path's data: commands, numbers and the arcs' flags.
struct Reader<'a> {
    s: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s: s.as_bytes(),
            i: 0,
        }
    }

    fn skip(&mut self) {
        while self
            .s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_whitespace() || *c == b',')
        {
            self.i += 1;
        }
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.i >= self.s.len()
    }

    fn at_number(&mut self) -> bool {
        self.skip();
        self.s
            .get(self.i)
            .is_some_and(|c| c.is_ascii_digit() || matches!(c, b'.' | b'-' | b'+'))
    }

    fn command(&mut self) -> Result<u8, String> {
        self.skip();
        match self.s.get(self.i) {
            Some(c) if c.is_ascii_alphabetic() => {
                self.i += 1;
                Ok(*c)
            }
            other => Err(format!("a command was expected, not {other:?}")),
        }
    }

    fn number(&mut self) -> Result<f32, String> {
        self.skip();
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
            self.i += 1;
        }
        let digits = |r: &mut Self| {
            let from = r.i;
            while r.s.get(r.i).is_some_and(u8::is_ascii_digit) {
                r.i += 1;
            }
            r.i > from
        };
        let whole = digits(self);
        let mut fraction = false;
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            fraction = digits(self);
        }
        if !whole && !fraction {
            return Err(format!("a number was expected at {start}"));
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            let mark = self.i;
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'-' | b'+')) {
                self.i += 1;
            }
            if !digits(self) {
                self.i = mark;
            }
        }
        std::str::from_utf8(&self.s[start..self.i])
            .ok()
            .and_then(|t| t.parse::<f32>().ok())
            .ok_or_else(|| format!("a number was expected at {start}"))
    }

    /// An arc's flag: one character, 0 or 1, with or without a space after.
    fn flag(&mut self) -> Result<bool, String> {
        self.skip();
        let c = self.s.get(self.i).copied();
        self.i += 1;
        match c {
            Some(b'0') => Ok(false),
            Some(b'1') => Ok(true),
            _ => Err(format!("an arc flag was expected at {}", self.i - 1)),
        }
    }
}

/// Builds figures from drawing commands.
#[derive(Default)]
struct Builder {
    figures: Vec<Figure>,
    open: Option<Figure>,
    at: Point,
    start: Point,
    filled: bool,
}

impl Builder {
    fn end_figure(&mut self) {
        if let Some(f) = self.open.take() {
            if !f.segments.is_empty() {
                self.figures.push(f);
            }
        }
    }

    fn move_to(&mut self, p: Point) {
        self.end_figure();
        self.open = Some(Figure {
            start: p,
            segments: Vec::new(),
            closed: false,
            filled: self.filled,
        });
        self.at = p;
        self.start = p;
    }

    fn push(&mut self, s: Segment) {
        if self.open.is_none() {
            // Drawing on after a close starts from the figure's start.
            let at = self.at;
            self.move_to(at);
        }
        if let Some(f) = self.open.as_mut() {
            f.segments.push(s);
        }
        self.at = s.end();
    }

    fn line_to(&mut self, p: Point) {
        self.push(Segment::Line(p));
    }

    fn cubic_to(&mut self, a: Point, b: Point, p: Point) {
        self.push(Segment::Cubic(a, b, p));
    }

    fn close(&mut self) {
        if let Some(mut f) = self.open.take() {
            f.closed = true;
            if !f.segments.is_empty() {
                self.figures.push(f);
            }
        }
        self.at = self.start;
    }

    fn finish(mut self) -> Vec<Figure> {
        self.end_figure();
        self.figures
    }

    /// An arc as SVG draws it (endpoint parameters, SVG 2 §9.5): cubic
    /// curves of at most a quarter turn each.
    fn arc_to(&mut self, radii: Point, rotation: f32, large: bool, sweep: bool, p: Point) {
        let from = self.at;
        if from == p {
            return;
        }
        let (mut rx, mut ry) = (f64::from(radii[0]).abs(), f64::from(radii[1]).abs());
        if rx == 0.0 || ry == 0.0 {
            self.line_to(p);
            return;
        }
        let phi = f64::from(rotation).to_radians();
        let (sin, cos) = phi.sin_cos();
        let (x0, y0) = (f64::from(from[0]), f64::from(from[1]));
        let (x1, y1) = (f64::from(p[0]), f64::from(p[1]));
        let (dx, dy) = ((x0 - x1) / 2.0, (y0 - y1) / 2.0);
        let xp = cos * dx + sin * dy;
        let yp = -sin * dx + cos * dy;
        let lambda = xp * xp / (rx * rx) + yp * yp / (ry * ry);
        if lambda > 1.0 {
            rx *= lambda.sqrt();
            ry *= lambda.sqrt();
        }
        let num = rx * rx * ry * ry - rx * rx * yp * yp - ry * ry * xp * xp;
        let den = rx * rx * yp * yp + ry * ry * xp * xp;
        let mut coef = (num / den).max(0.0).sqrt();
        if large == sweep {
            coef = -coef;
        }
        let cxp = coef * rx * yp / ry;
        let cyp = -coef * ry * xp / rx;
        let cx = cos * cxp - sin * cyp + (x0 + x1) / 2.0;
        let cy = sin * cxp + cos * cyp + (y0 + y1) / 2.0;
        let angle = |ux: f64, uy: f64, vx: f64, vy: f64| {
            let a = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
            if a.is_nan() {
                0.0
            } else {
                a
            }
        };
        let (ux, uy) = ((xp - cxp) / rx, (yp - cyp) / ry);
        let (vx, vy) = ((-xp - cxp) / rx, (-yp - cyp) / ry);
        let theta = angle(1.0, 0.0, ux, uy);
        let mut delta = angle(ux, uy, vx, vy);
        if !sweep && delta > 0.0 {
            delta -= std::f64::consts::TAU;
        } else if sweep && delta < 0.0 {
            delta += std::f64::consts::TAU;
        }
        let pieces = (delta.abs() / std::f64::consts::FRAC_PI_2 - 1e-9)
            .ceil()
            .max(1.0) as usize;
        let step = delta / pieces as f64;
        let k = 4.0 / 3.0 * (step / 4.0).tan();
        let on = |t: f64, along: f64| -> Point {
            // A point of the unit circle at `t`, moved `along` its tangent,
            // on the ellipse.
            let (s, c) = t.sin_cos();
            let (ux, uy) = (c - along * s, s + along * c);
            [
                (cx + rx * cos * ux - ry * sin * uy) as f32,
                (cy + rx * sin * ux + ry * cos * uy) as f32,
            ]
        };
        for i in 0..pieces {
            let t1 = theta + step * i as f64;
            let t2 = t1 + step;
            let end = if i + 1 == pieces { p } else { on(t2, 0.0) };
            self.cubic_to(on(t1, k), on(t2, -k), end);
        }
    }
}

/// A path's data (`d`) drawn into `b`.
fn path(d: &str, b: &mut Builder) -> Result<(), String> {
    let mut r = Reader::new(d);
    // The last control point of a cubic or a quadratic curve, for the
    // smooth curves after it.
    let mut last_cubic: Option<Point> = None;
    let mut last_quad: Option<Point> = None;
    while !r.done() {
        let command = r.command()?;
        let relative = command.is_ascii_lowercase();
        let mut first = true;
        loop {
            let base = if relative { b.at } else { [0.0, 0.0] };
            let pair = |r: &mut Reader| -> Result<Point, String> {
                Ok([base[0] + r.number()?, base[1] + r.number()?])
            };
            let (mut cubic, mut quad) = (None, None);
            match command.to_ascii_uppercase() {
                b'M' => {
                    let p = pair(&mut r)?;
                    if first {
                        b.move_to(p);
                    } else {
                        b.line_to(p);
                    }
                }
                b'L' => {
                    let p = pair(&mut r)?;
                    b.line_to(p);
                }
                b'H' => {
                    let x = r.number()? + if relative { b.at[0] } else { 0.0 };
                    b.line_to([x, b.at[1]]);
                }
                b'V' => {
                    let y = r.number()? + if relative { b.at[1] } else { 0.0 };
                    b.line_to([b.at[0], y]);
                }
                b'C' => {
                    let (c1, c2, p) = (pair(&mut r)?, pair(&mut r)?, pair(&mut r)?);
                    b.cubic_to(c1, c2, p);
                    cubic = Some(c2);
                }
                b'S' => {
                    let at = b.at;
                    let c1 = last_cubic.map_or(at, |c| [2.0 * at[0] - c[0], 2.0 * at[1] - c[1]]);
                    let (c2, p) = (pair(&mut r)?, pair(&mut r)?);
                    b.cubic_to(c1, c2, p);
                    cubic = Some(c2);
                }
                b'Q' => {
                    let (q, p) = (pair(&mut r)?, pair(&mut r)?);
                    quad_to(b, q, p);
                    quad = Some(q);
                }
                b'T' => {
                    let at = b.at;
                    let q = last_quad.map_or(at, |c| [2.0 * at[0] - c[0], 2.0 * at[1] - c[1]]);
                    let p = pair(&mut r)?;
                    quad_to(b, q, p);
                    quad = Some(q);
                }
                b'A' => {
                    let radii = [r.number()?, r.number()?];
                    let rotation = r.number()?;
                    let (large, sweep) = (r.flag()?, r.flag()?);
                    let p = pair(&mut r)?;
                    b.arc_to(radii, rotation, large, sweep, p);
                }
                b'Z' => b.close(),
                other => return Err(format!("unknown command {}", other as char)),
            }
            last_cubic = cubic;
            last_quad = quad;
            first = false;
            if command.eq_ignore_ascii_case(&b'z') || !r.at_number() {
                break;
            }
        }
    }
    Ok(())
}

fn quad_to(b: &mut Builder, q: Point, p: Point) {
    let at = b.at;
    b.cubic_to(lerp(at, q, 2.0 / 3.0), lerp(p, q, 2.0 / 3.0), p);
}

/// An ellipse as SVG 2 draws it: four quarter arcs, clockwise from its
/// right end.
fn ellipse(b: &mut Builder, cx: f32, cy: f32, rx: f32, ry: f32) {
    if rx <= 0.0 || ry <= 0.0 {
        return;
    }
    b.move_to([cx + rx, cy]);
    for p in [[cx, cy + ry], [cx - rx, cy], [cx, cy - ry], [cx + rx, cy]] {
        b.arc_to([rx, ry], 0.0, false, true, p);
    }
    b.close();
}

/// A rectangle with rounded corners as SVG 2 draws it, clockwise from the
/// end of its top-left corner.
fn rect(b: &mut Builder, x: f32, y: f32, w: f32, h: f32, rx: f32, ry: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = [rx, ry];
    b.move_to([x + rx, y]);
    b.line_to([x + w - rx, y]);
    b.arc_to(r, 0.0, false, true, [x + w, y + ry]);
    b.line_to([x + w, y + h - ry]);
    b.arc_to(r, 0.0, false, true, [x + w - rx, y + h]);
    b.line_to([x + rx, y + h]);
    b.arc_to(r, 0.0, false, true, [x, y + h - ry]);
    b.line_to([x, y + ry]);
    b.arc_to(r, 0.0, false, true, [x + rx, y]);
    b.close();
}

#[cfg(windows)]
pub use draw::{composition_path, draw, fill, geometries_made, paint};

#[cfg(windows)]
mod draw {
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    use windows::core::{implement, Interface, Ref, Result};
    use windows::Graphics::{IGeometrySource2D, IGeometrySource2D_Impl};
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
        D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1DeviceContext, ID2D1Factory, ID2D1Geometry, ID2D1PathGeometry,
        ID2D1StrokeStyle, D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID,
        D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_LINE_JOIN_ROUND, D2D1_STROKE_STYLE_PROPERTIES,
    };
    use windows::Win32::System::WinRT::Graphics::Direct2D::{
        IGeometrySource2DInterop, IGeometrySource2DInterop_Impl,
    };
    use windows::UI::Composition::CompositionPath;
    use windows_numerics::{Matrix3x2, Vector2};

    use super::{Icon, Outline, Segment, LUCIDE_BOX};
    use crate::layout::Direction;
    use crate::surface::d2d;
    use crate::tokens::{icon::STROKE, Color};

    /// Geometries made for one Direct2D factory (the device's: a new
    /// device brings a new one).
    #[derive(Default)]
    struct Cache {
        factory: Option<ID2D1Factory>,
        stroke: Option<ID2D1StrokeStyle>,
        geometries: HashMap<Icon, ID2D1PathGeometry>,
    }

    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::default();
        static MADE: Cell<u64> = const { Cell::new(0) };
        /// The factory composition paths are made with.
        static PATHS: RefCell<Option<ID2D1Factory>> = const { RefCell::new(None) };
    }

    /// How many icon geometries this thread has made: one per icon and
    /// Direct2D factory.
    pub fn geometries_made() -> u64 {
        MADE.with(Cell::get)
    }

    fn point(p: [f32; 2]) -> Vector2 {
        Vector2 { X: p[0], Y: p[1] }
    }

    /// `outline` as a Direct2D geometry made by `factory`.
    fn geometry(factory: &ID2D1Factory, outline: &Outline) -> Result<ID2D1PathGeometry> {
        // SAFETY: the sink is closed before the geometry is used.
        unsafe {
            let geometry = factory.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            for f in &outline.figures {
                let begin = if f.filled {
                    D2D1_FIGURE_BEGIN_FILLED
                } else {
                    D2D1_FIGURE_BEGIN_HOLLOW
                };
                sink.BeginFigure(point(f.start), begin);
                for s in &f.segments {
                    match *s {
                        Segment::Line(p) => sink.AddLine(point(p)),
                        Segment::Cubic(a, b, p) => sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                            point1: point(a),
                            point2: point(b),
                            point3: point(p),
                        }),
                    }
                }
                sink.EndFigure(if f.closed {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    D2D1_FIGURE_END_OPEN
                });
            }
            sink.Close()?;
            Ok(geometry)
        }
    }

    /// Draws `icon` in `colour` in a square of `size` DIPs whose top-left
    /// corner is at `origin`, with a stroke of 1.5 DIPs whatever its size;
    /// mirrored right to left when it points a way.
    pub fn draw(
        dc: &ID2D1DeviceContext,
        icon: Icon,
        origin: (f32, f32),
        size: f32,
        colour: Color,
        direction: Direction,
    ) -> Result<()> {
        // SAFETY: Direct2D calls on a context between BeginDraw and
        // EndDraw; the transform is put back as it was.
        unsafe {
            let factory = dc.GetFactory()?;
            let (geometry, stroke) = CACHE.with(|cache| -> Result<_> {
                let mut cache = cache.borrow_mut();
                if cache.factory.as_ref() != Some(&factory) {
                    *cache = Cache {
                        factory: Some(factory.clone()),
                        ..Cache::default()
                    };
                }
                let stroke = match &cache.stroke {
                    Some(s) => s.clone(),
                    None => {
                        let s = factory.CreateStrokeStyle(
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
                        cache.stroke = Some(s.clone());
                        s
                    }
                };
                let geometry = match cache.geometries.get(&icon) {
                    Some(g) => g.clone(),
                    None => {
                        let g = geometry(&factory, icon.outline())?;
                        MADE.with(|m| m.set(m.get() + 1));
                        cache.geometries.insert(icon, g.clone());
                        g
                    }
                };
                Ok((geometry, stroke))
            })?;
            let scale = size / LUCIDE_BOX;
            let mirror = direction == Direction::Rtl && icon.mirrored();
            let local = Matrix3x2 {
                M11: if mirror { -scale } else { scale },
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: origin.0 + if mirror { size } else { 0.0 },
                M32: origin.1,
            };
            let mut before = Matrix3x2::default();
            dc.GetTransform(&mut before);
            dc.SetTransform(&then(&local, &before));
            let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
            if icon.outline().figures.iter().any(|f| f.filled) {
                dc.FillGeometry(&geometry, &brush, None);
            }
            dc.DrawGeometry(&geometry, &brush, STROKE / scale, &stroke);
            dc.SetTransform(&before);
        }
        Ok(())
    }

    /// Fills `outline`, drawn in a square `view` units across, in `colour`
    /// in a square of `size` DIPs whose top-left corner is at `origin`,
    /// even-odd (SVG's `fill-rule="evenodd"`): an app's mark, never
    /// mirrored.
    pub fn fill(
        dc: &ID2D1DeviceContext,
        outline: &Outline,
        view: f32,
        origin: (f32, f32),
        size: f32,
        colour: Color,
    ) -> Result<()> {
        // SAFETY: Direct2D calls on a context between BeginDraw and
        // EndDraw; the transform is put back as it was.
        unsafe {
            let factory = dc.GetFactory()?;
            let geometry = geometry(&factory, outline)?;
            let scale = size / view;
            let local = Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: origin.0,
                M32: origin.1,
            };
            let mut before = Matrix3x2::default();
            dc.GetTransform(&mut before);
            dc.SetTransform(&then(&local, &before));
            let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
            dc.FillGeometry(&geometry, &brush, None);
            dc.SetTransform(&before);
        }
        Ok(())
    }

    /// Paints `outline`, drawn in a square `view` units across, in a square
    /// of `size` DIPs whose top-left corner is at `origin`: its filled
    /// figures in `fill` (even-odd), then every figure stroked `width` DIPs
    /// in `stroke`, with `02` §6's round caps and joins. A picture of more
    /// than one colour is painted part by part (the weather's).
    pub fn paint(
        dc: &ID2D1DeviceContext,
        outline: &Outline,
        view: f32,
        origin: (f32, f32),
        size: f32,
        fill: Option<Color>,
        stroke: Option<(Color, f32)>,
    ) -> Result<()> {
        // SAFETY: Direct2D calls on a context between BeginDraw and
        // EndDraw; the transform is put back as it was.
        unsafe {
            let factory = dc.GetFactory()?;
            let geometry = geometry(&factory, outline)?;
            let style = factory.CreateStrokeStyle(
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
            let scale = size / view;
            let local = Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: origin.0,
                M32: origin.1,
            };
            let mut before = Matrix3x2::default();
            dc.GetTransform(&mut before);
            dc.SetTransform(&then(&local, &before));
            if let Some(colour) = fill {
                let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
                dc.FillGeometry(&geometry, &brush, None);
            }
            if let Some((colour, width)) = stroke {
                let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
                dc.DrawGeometry(&geometry, &brush, width / scale, &style);
            }
            dc.SetTransform(&before);
        }
        Ok(())
    }

    /// `a`, then `b`.
    fn then(a: &Matrix3x2, b: &Matrix3x2) -> Matrix3x2 {
        Matrix3x2 {
            M11: a.M11 * b.M11 + a.M12 * b.M21,
            M12: a.M11 * b.M12 + a.M12 * b.M22,
            M21: a.M21 * b.M11 + a.M22 * b.M21,
            M22: a.M21 * b.M12 + a.M22 * b.M22,
            M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
            M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
        }
    }

    /// An outline handed to the compositor: the geometry it reads, and the
    /// same outline again for a factory of its own.
    #[implement(IGeometrySource2D, IGeometrySource2DInterop)]
    struct Source {
        outline: Outline,
        geometry: ID2D1Geometry,
    }

    impl IGeometrySource2D_Impl for Source_Impl {}

    impl IGeometrySource2DInterop_Impl for Source_Impl {
        fn GetGeometry(&self) -> Result<ID2D1Geometry> {
            Ok(self.geometry.clone())
        }

        fn TryGetGeometryUsingFactory(&self, factory: Ref<ID2D1Factory>) -> Result<ID2D1Geometry> {
            geometry(factory.ok()?, &self.outline)?.cast()
        }
    }

    /// `outline` (in Lucide's units) as a path for the compositor's shapes.
    pub fn composition_path(outline: &Outline) -> Result<CompositionPath> {
        let factory = PATHS.with(|f| -> Result<ID2D1Factory> {
            let mut f = f.borrow_mut();
            if let Some(f) = f.as_ref() {
                return Ok(f.clone());
            }
            // SAFETY: creates a factory; nothing is passed in.
            let made: ID2D1Factory =
                unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
            *f = Some(made.clone());
            Ok(made)
        })?;
        let source: IGeometrySource2D = Source {
            outline: outline.clone(),
            geometry: geometry(&factory, outline)?.cast()?,
        }
        .into();
        CompositionPath::Create(&source)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Point, b: Point) -> bool {
        distance2(a, b) < 1e-6
    }

    /// The notice that goes with the program says how many it carries.
    #[test]
    fn the_notice_counts_every_icon() {
        let notice = include_str!("../../../build/notices/icons.txt");
        let says = format!("path data of {} Lucide icons", Icon::ALL.len());
        assert!(notice.contains(&says), "{says}");
    }

    #[test]
    fn every_icon_reads_and_stays_in_its_box() {
        for &icon in Icon::ALL {
            let svg = icon.svg();
            let outline = Outline::from_svg(svg).unwrap_or_else(|e| panic!("{icon:?}: {e}"));
            assert!(!outline.figures.is_empty(), "{icon:?}");
            let [l, t, r, b] = outline.bounds();
            assert!(
                l >= 0.0 && t >= 0.0 && r <= LUCIDE_BOX && b <= LUCIDE_BOX,
                "{icon:?}: {:?}",
                outline.bounds()
            );
            // The released file, unchanged: Lucide's stroke and box.
            assert!(svg.contains(r#"viewBox="0 0 24 24""#), "{icon:?}");
            assert!(svg.contains(r#"stroke-width="2""#), "{icon:?}");
        }
    }

    #[test]
    fn the_files_carried_are_the_icons_listed() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("icons/lucide");
        let mut files: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().into_string().unwrap();
                name.strip_suffix(".svg").map(str::to_owned)
            })
            .collect();
        files.sort();
        let listed: Vec<&str> = Icon::ALL.iter().map(|i| i.name()).collect();
        assert_eq!(files, listed);
        let mut sorted = listed.clone();
        sorted.sort_unstable();
        assert_eq!(listed, sorted, "in the order of their names");
    }

    #[test]
    fn paths_read_as_svg_writes_them() {
        // Numbers run together, implicit lines after a move, relative
        // commands, arcs with flags and no spaces, smooth curves.
        let o = Outline::from_svg(
            r#"<path d="m2 2 20 20M5 5a2 2 0 0 1 3.008-1.728l11.997 6.998.5.5z" />
               <path d="M1 1h2v2H1V1" /><path d="M0 0c1 0 2 1 2 2s1 2 2 2" />
               <path d="M4 4a1 1 0 011 1" />"#,
        )
        .unwrap();
        assert_eq!(o.figures.len(), 5);
        let f = &o.figures[0];
        assert_eq!((f.start, f.segments.len()), ([2.0, 2.0], 1));
        assert_eq!(f.segments[0], Segment::Line([22.0, 22.0]));
        // The arc turns a third of a circle: two curves.
        let f = &o.figures[1];
        let ends: Vec<Point> = f.segments.iter().map(|s| s.end()).collect();
        assert!(f.closed && ends.len() == 4, "{ends:?}");
        assert!(close(ends[1], [8.008, 3.272]));
        assert!(close(ends[2], [8.008 + 11.997, 3.272 + 6.998]));
        assert!(close(ends[3], [20.505, 10.77]));
        let f = &o.figures[2];
        let ends: Vec<Point> = f.segments.iter().map(|s| s.end()).collect();
        assert_eq!(ends, vec![[3.0, 1.0], [3.0, 3.0], [1.0, 3.0], [1.0, 1.0]]);
        // The smooth curve's first control point mirrors the last one.
        let Segment::Cubic(c1, _, p) = o.figures[3].segments[1] else {
            panic!("a curve");
        };
        assert_eq!((c1, p), ([2.0, 3.0], [4.0, 4.0]));
        assert!(close(
            o.figures[4].segments.last().unwrap().end(),
            [5.0, 5.0]
        ));
    }

    #[test]
    fn arcs_and_shapes_follow_their_circles() {
        // A circle of radius 10: every point of its curves is 10 from its
        // middle, within a hundredth.
        let o = Outline::from_svg(r#"<circle cx="12" cy="12" r="10" />"#).unwrap();
        let f = &o.figures[0];
        assert!(f.closed && f.segments.len() == 4);
        let mut at = f.start;
        for s in &f.segments {
            let Segment::Cubic(a, b, p) = *s else {
                panic!("a curve");
            };
            for t in [0.0, 0.25, 0.5, 0.75, 1.0] {
                let q = cubic_at(at, &[a, b, p], t);
                let r = distance2(q, [12.0, 12.0]).sqrt();
                assert!((r - 10.0).abs() < 0.01, "{r}");
            }
            at = p;
        }
        // A rounded rectangle: four sides and four corners; a line.
        let o = Outline::from_svg(
            r#"<rect x="14" y="3" width="5" height="18" rx="1" /><line x1="1" x2="3" y1="2" y2="2"/>"#,
        )
        .unwrap();
        assert_eq!(o.figures[0].segments.len(), 8);
        let bounds = o.bounds();
        for (b, want) in bounds.iter().zip([1.0, 2.0, 19.0, 21.0]) {
            assert!((b - want).abs() < 1e-5, "{bounds:?}");
        }
    }

    #[test]
    fn matched_outlines_are_alike_and_still_look_as_they_did() {
        for (a, b) in [
            (Icon::Play, Icon::Pause),
            (Icon::Mic, Icon::MicOff),
            (Icon::Copy, Icon::Check),
            (Icon::Lock, Icon::LockOpen),
        ] {
            let (ma, mb) = a.outline().matched(b.outline());
            assert_eq!(ma.figures.len(), mb.figures.len(), "{a:?}");
            for (fa, fb) in ma.figures.iter().zip(&mb.figures) {
                assert_eq!(fa.segments.len(), fb.segments.len(), "{a:?}");
                assert!(fa
                    .segments
                    .iter()
                    .chain(&fb.segments)
                    .all(|s| matches!(s, Segment::Cubic(..))));
            }
            // Every figure of the original is still drawn: its points lie
            // on a matched figure.
            for (original, matched) in [(a.outline(), &ma), (b.outline(), &mb)] {
                for f in &original.figures {
                    let on = |p: Point| {
                        matched.figures.iter().any(|m| {
                            close(m.start, p) || m.segments.iter().any(|s| close(s.end(), p))
                        })
                    };
                    assert!(on(f.start), "{a:?} {b:?}: {:?}", f.start);
                    assert!(f.segments.iter().all(|s| on(s.end())), "{a:?} {b:?}");
                }
            }
            // Half way, it is between the two.
            let half = ma.mix(&mb, 0.5);
            assert_eq!(half.segments(), ma.segments());
            assert_eq!(ma.mix(&mb, 0.0), ma);
            assert_eq!(ma.mix(&mb, 1.0), mb);
        }
    }

    #[test]
    fn a_figure_with_no_partner_grows_from_under_a_stroke() {
        // Play is one figure, pause two: the second bar of pause grows from
        // a point on play's outline.
        let (ma, _) = Icon::Play.outline().matched(Icon::Pause.outline());
        let lone = ma
            .figures
            .iter()
            .find(|f| f.segments.iter().all(|s| s.end() == f.start))
            .expect("a figure of no length");
        let play = Icon::Play.outline().cubics();
        let mut on_play = false;
        for f in &play {
            let mut at = f.start;
            for c in &f.curves {
                on_play |= [0.0, 0.25, 0.5, 0.75, 1.0]
                    .iter()
                    .any(|&t| close(cubic_at(at, c, t), lone.start));
                at = c[2];
            }
        }
        assert!(on_play, "{:?}", lone.start);
    }

    #[test]
    fn closed_figures_start_where_they_travel_least() {
        // The same square started at another corner and drawn the other
        // way: matched, nothing travels.
        let a = Outline::from_svg(r#"<path d="M0 0H4V4H0Z" />"#).unwrap();
        let b = Outline::from_svg(r#"<path d="M4 4V0H0V4Z" />"#).unwrap();
        let (ma, mb) = a.matched(&b);
        let half = ma.mix(&mb, 0.5);
        for (x, y) in half.figures[0].segments.iter().zip(&ma.figures[0].segments) {
            assert!(close(x.end(), y.end()), "{x:?} {y:?}");
        }
    }

    #[test]
    fn only_icons_that_point_a_way_are_mirrored() {
        // And the panel at the start edge: the sidebar is on the right
        // right to left. The arrow that leaves its box is not: Windows'
        // Settings in Arabic draws it as it is.
        let mirrored: Vec<Icon> = Icon::ALL.iter().copied().filter(|i| i.mirrored()).collect();
        assert_eq!(
            mirrored,
            vec![
                Icon::ArrowRight,
                Icon::ChevronLeft,
                Icon::ChevronRight,
                Icon::PanelLeft
            ]
        );
    }

    /// Every icon of a Lucide release reads: `VANTA_LUCIDE=<release's
    /// icons folder> cargo test -p vanta-ui --lib every_lucide_icon --
    /// --ignored`, before an icon is added.
    #[test]
    #[ignore = "needs a Lucide release"]
    fn every_lucide_icon_reads() {
        let dir = std::env::var("VANTA_LUCIDE").expect("VANTA_LUCIDE names a folder");
        let mut read = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "svg") {
                continue;
            }
            let svg = std::fs::read_to_string(&path).unwrap();
            let outline =
                Outline::from_svg(&svg).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(!outline.figures.is_empty(), "{}", path.display());
            let [l, t, r, b] = outline.bounds();
            assert!(
                l >= -1.0 && t >= -1.0 && r <= 25.0 && b <= 25.0,
                "{}: {:?}",
                path.display(),
                outline.bounds()
            );
            read += 1;
        }
        assert!(read > 1000, "{read}");
    }
}
