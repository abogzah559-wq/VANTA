//! Themes (`04` S6): a picture or a looping video behind the island (at
//! rest and open), the notch, the overlay's plate, the clock's plate and,
//! when asked, the bar; with the colours taken from it and the scrim that
//! keeps everything on it legible. Plain data and arithmetic, tested
//! anywhere; the app decodes, draws and plays (`_dev/research/S6-themes.md`).
//!
//! A theme travels as a `.vantatheme` file: a zip holding `theme.json` (a
//! [`Pack`]: one theme or several) and each theme's media and still.
//! VANTA's own themes are installed beside it (`themes\`); the user's are
//! kept in `<data>\themes\`.
//!
//! Legibility (his condition: "everything clear, buttons clear"): text on a
//! theme takes its [`Colours`]; the scrim over the media is as dark as the
//! visible crop's lightest cell needs for 4.5:1 with the dimmer text (3:1
//! for controls follows: they take the lighter colour).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::bar_look::Rgb;

/// The format `theme.json` is written in.
pub const FORMAT: u32 = 1;
/// The manifest's name inside the zip.
pub const MANIFEST: &str = "theme.json";
/// A theme file's extension.
pub const EXTENSION: &str = "vantatheme";
/// Text on a theme stands this far from its background at the least
/// (WCAG AA, `04` S6), with a little room for rounding in the compositor.
pub const TEXT_CONTRAST: f32 = 4.5;
pub const CONTROL_CONTRAST: f32 = 3.0;
const MARGIN: f32 = 0.15;
/// A theme switch cross-fades in this long (`04` S6), seconds.
pub const CROSS_FADE: f32 = 0.240;
/// The luminance grid's cells along the media's longer side.
pub const GRID: u16 = 48;
/// The zoom a theme may take (1: the media just covers the surface).
pub const ZOOM: (f32, f32) = (1.0, 4.0);

/// What the user chose (in `Settings::themes`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Themes {
    /// The theme's id; none: the surfaces keep their own material.
    pub current: Option<String>,
    /// Whether the bar's background takes it too (`04` S6: optionally).
    pub on_bar: bool,
}

/// The contents of `theme.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pack {
    pub format: u32,
    pub themes: Vec<Theme>,
}

/// One theme.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    /// Unique among the themes VANTA knows: VANTA's own by name
    /// (`ember`), the user's `user-` and a number taken from its media.
    pub id: String,
    /// Its name in each language VANTA speaks (`en`, `ar`).
    pub name: BTreeMap<String, String>,
    pub media: Media,
    /// The media's still, a file in the zip: the picture itself, or a
    /// video's first frame (shown while the video is paused).
    pub still: String,
    /// The point kept in view (0 to 1 across and down the media).
    pub focus: [f32; 2],
    /// 1: the media just covers the surface.
    pub zoom: f32,
    /// How dark the corners grow (0: no vignette).
    #[serde(default)]
    pub vignette: f32,
    /// The media shows through a screen of dots.
    #[serde(default)]
    pub halftone: bool,
    /// Its lightest and darkest at each cell of the media over all its
    /// frames.
    pub grid: Grid,
    /// The colours taken from the media.
    pub colours: Colours,
    /// Whose work it is, when it is not VANTA's or the user's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit: Option<String>,
}

/// A theme's picture or video, a file in the zip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub file: String,
    pub kind: Kind,
    /// Pixels.
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Image,
    Video,
}

/// The media's luminance in cells: for each, the lightest and the darkest
/// it is in any frame, as the grey of the same luminance (0 to 255,
/// sRGB), row by row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    pub w: u16,
    pub h: u16,
    pub max: Vec<u8>,
    pub min: Vec<u8>,
}

/// The colours a theme takes from its media.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colours {
    /// Its most common light colour: text is white tinted towards it.
    pub tint: Rgb,
    /// Its most common dark colour: the scrim's; with nothing dark in it
    /// (a saturated blue is not dark by its lightness), its darkest tenth.
    pub shade: Rgb,
    /// Its most common vivid colour: the accent.
    pub accent: Rgb,
}

/// What a surface draws a theme with at its size: the scrim over the
/// media and the colours on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub scrim: Rgb,
    /// 0 to 1.
    pub scrim_alpha: f32,
    pub text: Rgb,
    pub secondary: Rgb,
    pub accent: Rgb,
    /// One colour for where the media cannot show (a notch's shoulders):
    /// its shade under the scrim.
    pub plate: Rgb,
}

/// The part of the media a surface shows, media pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Media pixels to surface units.
    pub scale: f32,
}

impl Theme {
    /// Its name in `lang`, else in English, else its id.
    pub fn name_in(&self, lang: &str) -> &str {
        self.name
            .get(lang)
            .or_else(|| self.name.get("en"))
            .map_or(self.id.as_str(), String::as_str)
    }

    /// The part of the media a `w` × `h` surface shows: the media covers
    /// it, made `zoom` times larger, its focus at the same fraction of the
    /// surface as of the media (CSS's `object-position`, the compositor's
    /// alignment ratios).
    pub fn crop(&self, w: f32, h: f32) -> Crop {
        crop(
            (self.media.width as f32, self.media.height as f32),
            (w, h),
            self.focus,
            self.zoom,
        )
    }

    /// How a surface draws it that is each of `sizes` in turn (the
    /// island at rest and open), its dimmest colour of its own `dimmest`
    /// (see [`look`]).
    pub fn look(&self, sizes: &[(f32, f32)], dimmest: Option<Rgb>) -> Look {
        let media = (self.media.width, self.media.height);
        let lightest = sizes
            .iter()
            .map(|&(w, h)| self.grid.lightest(&self.crop(w, h), media))
            .max()
            .unwrap_or(255);
        look(&self.colours, lightest, dimmest)
    }

    /// Whether the manifest's own numbers hold together.
    pub fn check(&self) -> Result<(), String> {
        let id = &self.id;
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(format!("theme id {id:?}: letters, digits and dashes only"));
        }
        if !self.name.contains_key("en") {
            return Err(format!("{id}: no English name"));
        }
        if self.media.width == 0 || self.media.height == 0 {
            return Err(format!("{id}: media of no size"));
        }
        let inside = |v: f32| (0.0..=1.0).contains(&v);
        if !inside(self.focus[0]) || !inside(self.focus[1]) {
            return Err(format!("{id}: focus outside the media"));
        }
        if !(ZOOM.0..=ZOOM.1).contains(&self.zoom) {
            return Err(format!("{id}: zoom {}", self.zoom));
        }
        if !inside(self.vignette) {
            return Err(format!("{id}: vignette {}", self.vignette));
        }
        let cells = usize::from(self.grid.w) * usize::from(self.grid.h);
        if cells == 0 || self.grid.max.len() != cells || self.grid.min.len() != cells {
            return Err(format!("{id}: grid of the wrong size"));
        }
        for file in [&self.media.file, &self.still] {
            if file.is_empty() || file.contains(['/', '\\', ':']) || file.starts_with('.') {
                return Err(format!("{id}: file name {file:?}"));
            }
        }
        Ok(())
    }
}

impl Pack {
    /// Reads `theme.json`; every theme checked, no id twice.
    pub fn read(json: &str) -> Result<Pack, String> {
        let pack: Pack = serde_json::from_str(json).map_err(|e| e.to_string())?;
        if pack.format != FORMAT {
            return Err(format!(
                "theme format {} (VANTA reads {FORMAT})",
                pack.format
            ));
        }
        if pack.themes.is_empty() {
            return Err("no theme in the file".into());
        }
        let mut seen = std::collections::HashSet::new();
        for t in &pack.themes {
            t.check()?;
            if !seen.insert(t.id.as_str()) {
                return Err(format!("theme {} twice", t.id));
            }
        }
        Ok(pack)
    }

    pub fn write(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// The part of a `media` (pixels) a `surface` shows.
pub fn crop(media: (f32, f32), surface: (f32, f32), focus: [f32; 2], zoom: f32) -> Crop {
    let (mw, mh) = (media.0.max(1.0), media.1.max(1.0));
    let (sw, sh) = (surface.0.max(1.0), surface.1.max(1.0));
    let scale = (sw / mw).max(sh / mh) * zoom.clamp(ZOOM.0, ZOOM.1);
    let (w, h) = ((sw / scale).min(mw), (sh / scale).min(mh));
    let at = |focus: f32, seen: f32, whole: f32| focus.clamp(0.0, 1.0) * (whole - seen).max(0.0);
    Crop {
        x: at(focus[0], w, mw),
        y: at(focus[1], h, mh),
        w,
        h,
        scale,
    }
}

/// The number a theme made from the user's own media is called by, taken
/// from its bytes as they are read (FNV-1a): the same media is the same
/// theme.
#[derive(Clone, Copy, Debug)]
pub struct Number(u64);

impl Default for Number {
    fn default() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }
}

impl Number {
    pub fn take(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }

    /// The theme's id.
    pub fn id(self) -> String {
        format!("user-{:016x}", self.0)
    }
}

/// The longest name a user's theme takes, characters.
pub const NAME_MOST: usize = 40;

/// `name` as a theme takes it: one line of at most [`NAME_MOST`]
/// characters; none when nothing of it is left.
pub fn named(name: &str) -> Option<String> {
    let name: String = name
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME_MOST)
        .collect();
    let name = name.trim_end();
    (!name.is_empty()).then(|| name.to_owned())
}

impl Grid {
    /// The grid of the same media turned `quarters` quarter turns
    /// clockwise.
    #[must_use]
    pub fn turned(&self, quarters: u8) -> Grid {
        let (w, h) = (usize::from(self.w), usize::from(self.h));
        let at = |values: &[u8]| -> Vec<u8> {
            let of = |x: usize, y: usize| values.get(y * w + x).copied().unwrap_or(0);
            match quarters % 4 {
                0 => values.to_vec(),
                1 => (0..w)
                    .flat_map(|y| (0..h).map(move |x| (y, h - 1 - x)))
                    .map(|(x, y)| of(x, y))
                    .collect(),
                2 => (0..h)
                    .flat_map(|y| (0..w).map(move |x| (w - 1 - x, h - 1 - y)))
                    .map(|(x, y)| of(x, y))
                    .collect(),
                _ => (0..w)
                    .flat_map(|y| (0..h).map(move |x| (w - 1 - y, x)))
                    .map(|(x, y)| of(x, y))
                    .collect(),
            }
        };
        let turned = quarters % 2 == 1;
        Grid {
            w: if turned { self.h } else { self.w },
            h: if turned { self.w } else { self.h },
            max: at(&self.max),
            min: at(&self.min),
        }
    }

    /// The lightest cell any part of `crop` falls in (sRGB grey).
    pub fn lightest(&self, crop: &Crop, media: (u32, u32)) -> u8 {
        let (gw, gh) = (usize::from(self.w), usize::from(self.h));
        if gw == 0 || gh == 0 || self.max.len() < gw * gh {
            return 255;
        }
        let cell_w = media.0.max(1) as f32 / gw as f32;
        let cell_h = media.1.max(1) as f32 / gh as f32;
        let span = |from: f32, len: f32, cell: f32, n: usize| {
            let a = (from / cell).floor().max(0.0) as usize;
            let b = ((from + len) / cell).ceil().max(1.0) as usize;
            (a.min(n - 1), b.min(n).max(a.min(n - 1) + 1))
        };
        let (x0, x1) = span(crop.x, crop.w, cell_w, gw);
        let (y0, y1) = span(crop.y, crop.h, cell_h, gh);
        let mut lightest = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                lightest = lightest.max(self.max[y * gw + x]);
            }
        }
        lightest
    }
}

/// How a surface whose media is at most `lightest` (sRGB grey) draws a
/// theme of `colours`: its scrim lies under the theme's `secondary` and
/// under `dimmest`, the dimmest colour the surface draws of its own.
pub fn look(colours: &Colours, lightest: u8, dimmest: Option<Rgb>) -> Look {
    let text = mix([255, 255, 255], colours.tint, 0.06);
    let secondary = mix(text, colours.shade, 0.22);
    // The scrim: the shade, made dark enough to lie under the dimmest text.
    let need = TEXT_CONTRAST + MARGIN;
    let dimmest = dimmest.map_or(luminance(secondary), |d| {
        luminance(d).min(luminance(secondary))
    });
    let allowed = grey_for(darkest_for(dimmest, need));
    let scrim = darken_to(colours.shade, allowed.saturating_sub(12));
    let s = f32::from(grey(scrim));
    let g = f32::from(lightest);
    let a = f32::from(allowed);
    let scrim_alpha = if g <= a {
        0.0
    } else {
        ((g - a) / (g - s).max(1.0)).clamp(0.0, 1.0)
    };
    // The accent: as vivid as the media's, light enough for a control over
    // the darkest the scrim leaves.
    let ground = srgb_grey(a);
    let accent = lighten_until(colours.accent, |c| {
        contrast_lum(luminance(c), ground) >= CONTROL_CONTRAST + MARGIN
    });
    Look {
        scrim,
        scrim_alpha,
        text,
        secondary,
        accent,
        plate: mix(colours.shade, scrim, scrim_alpha),
    }
}

/// The colours of a picture's pixels (RGBA, row by row).
pub fn colours(rgba: &[u8]) -> Colours {
    // Buckets of hue and lightness; each pixel counted once, the vivid
    // and the light and dark apart.
    let mut light: BTreeMap<(u8, u8), (u64, [u64; 3])> = BTreeMap::new();
    let mut dark = light.clone();
    let mut vivid = light.clone();
    let add = |m: &mut BTreeMap<(u8, u8), (u64, [u64; 3])>, key, p: &[u8; 4], w: u64| {
        let e = m.entry(key).or_insert((0, [0; 3]));
        e.0 += w;
        for (sum, &v) in e.1.iter_mut().zip(p) {
            *sum += u64::from(v) * w;
        }
    };
    for p in rgba.as_chunks::<4>().0.iter().step_by(3) {
        let (h, s, l) = hsl([p[0], p[1], p[2]]);
        let key = ((h / 30.0) as u8, (s * 4.0) as u8);
        if l > 0.6 {
            add(&mut light, key, p, 1);
        } else if l < 0.3 {
            add(&mut dark, key, p, 1);
        }
        if s > 0.35 && (0.25..=0.85).contains(&l) {
            add(&mut vivid, key, p, (s * 100.0) as u64);
        }
    }
    let top = |m: &BTreeMap<(u8, u8), (u64, [u64; 3])>, otherwise: Rgb| {
        m.values()
            .max_by_key(|(n, _)| *n)
            .filter(|(n, _)| *n > 0)
            .map_or(otherwise, |(n, sum)| {
                [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]
            })
    };
    let tint = top(&light, [255, 255, 255]);
    let shade = top(&dark, darkest_tenth(rgba));
    let accent = top(&vivid, tint);
    Colours {
        tint,
        shade,
        accent,
    }
}

/// The mean colour of the darkest tenth of `rgba`'s pixels (by luminance,
/// the same pixels [`colours`] counts); black for none.
fn darkest_tenth(rgba: &[u8]) -> Rgb {
    let pixels = || rgba.as_chunks::<4>().0.iter().step_by(3);
    let mut count = [0u64; 256];
    for p in pixels() {
        count[usize::from(grey([p[0], p[1], p[2]]))] += 1;
    }
    let total: u64 = count.iter().sum();
    let mut seen = 0;
    let mut most = 255u8;
    for (g, n) in count.iter().enumerate() {
        seen += n;
        if seen * 10 >= total {
            most = g as u8;
            break;
        }
    }
    let (mut n, mut sum) = (0u64, [0u64; 3]);
    for p in pixels().filter(|p| grey([p[0], p[1], p[2]]) <= most) {
        n += 1;
        for (sum, &v) in sum.iter_mut().zip(p) {
            *sum += u64::from(v);
        }
    }
    if n == 0 {
        return [0, 0, 0];
    }
    [(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8]
}

/// The luminance grid of a frame (RGBA, `w` × `h`), cells along the
/// longer side `GRID`.
pub fn grid(rgba: &[u8], w: u32, h: u32) -> Grid {
    let (w, h) = (w.max(1) as usize, h.max(1) as usize);
    let long = w.max(h) as f32;
    let gw = ((w as f32 / long * f32::from(GRID)).round() as usize).max(1);
    let gh = ((h as f32 / long * f32::from(GRID)).round() as usize).max(1);
    let mut max = vec![0u8; gw * gh];
    let mut min = vec![255u8; gw * gh];
    for y in 0..h {
        let cy = (y * gh / h).min(gh - 1);
        for x in 0..w {
            let at = (y * w + x) * 4;
            let Some(p) = rgba.get(at..at + 3) else {
                continue;
            };
            let g = grey([p[0], p[1], p[2]]);
            let cell = cy * gw + (x * gw / w).min(gw - 1);
            max[cell] = max[cell].max(g);
            min[cell] = min[cell].min(g);
        }
    }
    Grid {
        w: gw as u16,
        h: gh as u16,
        max,
        min,
    }
}

impl Grid {
    /// Takes in another frame's grid (the same size): each cell's
    /// lightest and darkest over both.
    pub fn merge(&mut self, other: &Grid) {
        if (self.w, self.h) != (other.w, other.h) {
            return;
        }
        for (a, b) in self.max.iter_mut().zip(&other.max) {
            *a = (*a).max(*b);
        }
        for (a, b) in self.min.iter_mut().zip(&other.min) {
            *a = (*a).min(*b);
        }
    }
}

/// WCAG 2's relative luminance of an sRGB colour.
pub fn luminance(c: Rgb) -> f32 {
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

/// The contrast ratio of two colours (1 to 21).
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    contrast_lum(luminance(a), luminance(b))
}

fn contrast_lum(a: f32, b: f32) -> f32 {
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn linear(v: u8) -> f32 {
    let v = f32::from(v) / 255.0;
    if v <= 0.040_45 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn encode(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

/// The grey of a colour's luminance (sRGB, 0 to 255).
pub fn grey(c: Rgb) -> u8 {
    grey_for(luminance(c))
}

fn grey_for(l: f32) -> u8 {
    (encode(l) * 255.0).round() as u8
}

fn srgb_grey(g: f32) -> f32 {
    linear(g.clamp(0.0, 255.0) as u8)
}

/// The lightest luminance a background may have for `need`:1 with a
/// colour of luminance `l` over it.
fn darkest_for(l: f32, need: f32) -> f32 {
    ((l + 0.05) / need - 0.05).max(0.0)
}

fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (f32::from(x) * (1.0 - t) + f32::from(y) * t).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

/// `c`, darkened (its hue kept) until its grey is at most `most`.
fn darken_to(c: Rgb, most: u8) -> Rgb {
    let mut c = c;
    for _ in 0..64 {
        if grey(c) <= most {
            break;
        }
        c = mix(c, [0, 0, 0], 0.08);
    }
    c
}

/// `c`, lightened towards white until `ok` holds (white at the last).
fn lighten_until(c: Rgb, ok: impl Fn(Rgb) -> bool) -> Rgb {
    let mut c = c;
    for _ in 0..64 {
        if ok(c) {
            return c;
        }
        c = mix(c, [255, 255, 255], 0.08);
    }
    [255, 255, 255]
}

/// Hue (degrees), saturation and lightness, 0 to 1.
fn hsl(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if max == r {
        60.0 * (((g - b) / d).rem_euclid(6.0))
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    (h, s.min(1.0), l)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(w: u32, h: u32, grid: Grid, colours: Colours) -> Theme {
        Theme {
            id: "test".into(),
            name: [("en".to_string(), "Test".to_string())].into(),
            media: Media {
                file: "media.mp4".into(),
                kind: Kind::Video,
                width: w,
                height: h,
            },
            still: "still.png".into(),
            focus: [0.5, 0.5],
            zoom: 1.0,
            vignette: 0.0,
            halftone: false,
            grid,
            colours,
            credit: None,
        }
    }

    fn flat(g: u8, w: u16, h: u16) -> Grid {
        let n = usize::from(w) * usize::from(h);
        Grid {
            w,
            h,
            max: vec![g; n],
            min: vec![g; n],
        }
    }

    const GREYS: Colours = Colours {
        tint: [240, 240, 240],
        shade: [20, 20, 24],
        accent: [80, 120, 255],
    };

    #[test]
    fn a_wide_surface_shows_a_band_of_a_tall_video_round_its_focus() {
        // A 1080 × 1920 video behind a 300 × 20 plate: the whole width, a
        // band 72 pixels high.
        let c = crop((1080.0, 1920.0), (300.0, 20.0), [0.5, 0.5], 1.0);
        assert!(
            (c.w - 1080.0).abs() < 0.01 && (c.h - 72.0).abs() < 0.01,
            "{c:?}"
        );
        assert!((c.y - (960.0 - 36.0)).abs() < 0.01);
        // Its focus near the top: the band stops at the edge.
        let c = crop((1080.0, 1920.0), (300.0, 20.0), [0.5, 0.0], 1.0);
        assert_eq!(c.y, 0.0);
        // Twice the zoom: half as much of it.
        let c = crop((1080.0, 1920.0), (300.0, 20.0), [0.5, 0.5], 2.0);
        assert!(
            (c.w - 540.0).abs() < 0.01 && (c.x - 270.0).abs() < 0.01,
            "{c:?}"
        );
    }

    #[test]
    fn the_scrim_is_as_dark_as_the_lightest_cell_in_view_needs() {
        // Light everywhere: the dimmer text still reads at 4.5:1 over the
        // media with its scrim, the lighter at more.
        for lightest in [0u8, 60, 120, 200, 255] {
            let l = look(&GREYS, lightest, None);
            let under = composite(lightest, l.scrim, l.scrim_alpha);
            let c = contrast(l.secondary, under);
            assert!(c >= TEXT_CONTRAST, "{lightest}: {c}");
            assert!(contrast(l.text, under) >= c);
            assert!(
                contrast(l.accent, under) >= CONTROL_CONTRAST,
                "{lightest}: accent"
            );
        }
        // Dark media wants no scrim at all.
        assert_eq!(look(&GREYS, 20, None).scrim_alpha, 0.0);
        // A light one wants more than a mid one.
        assert!(look(&GREYS, 250, None).scrim_alpha > look(&GREYS, 150, None).scrim_alpha);
        // Dimmer text wants a darker scrim.
        let island = look(&GREYS, 200, Some([0xA1, 0xA1, 0xAA]));
        let under = composite(200, island.scrim, island.scrim_alpha);
        assert!(contrast([0xA1, 0xA1, 0xAA], under) >= TEXT_CONTRAST);
        assert!(island.scrim_alpha > look(&GREYS, 200, None).scrim_alpha);
    }

    /// `alpha` of `scrim` over a grey `g`, as the compositor blends (in
    /// sRGB).
    fn composite(g: u8, scrim: Rgb, alpha: f32) -> Rgb {
        scrim.map(|s| (f32::from(g) * (1.0 - alpha) + f32::from(s) * alpha).round() as u8)
    }

    #[test]
    fn the_lightest_cell_is_taken_only_from_what_shows() {
        // A dark media with one light cell at its top: a band in the
        // middle does not see it, one at the top does.
        let mut g = flat(30, 27, 48);
        g.max[3] = 250;
        let t = theme(1080, 1920, g, GREYS);
        assert_eq!(t.grid.lightest(&t.crop(300.0, 20.0), (1080, 1920)), 30);
        let mut top = t.clone();
        top.focus = [0.5, 0.0];
        assert_eq!(top.grid.lightest(&top.crop(300.0, 20.0), (1080, 1920)), 250);
        assert!(
            top.look(&[(300.0, 20.0)], None).scrim_alpha
                > t.look(&[(300.0, 20.0)], None).scrim_alpha
        );
        // A surface of two sizes takes the worse.
        let both = top.look(&[(300.0, 20.0), (300.0, 200.0)], None);
        assert!(both.scrim_alpha >= top.look(&[(300.0, 20.0)], None).scrim_alpha);
    }

    #[test]
    fn a_grid_keeps_each_cell_s_lightest_and_darkest_over_frames() {
        // 96 × 48 pixels (two a cell each way), black but one white pixel;
        // then all grey.
        let mut px = vec![0u8; 96 * 48 * 4];
        px[..4].copy_from_slice(&[255, 255, 255, 255]);
        let mut g = grid(&px, 96, 48);
        assert_eq!((g.w, g.h), (48, 24));
        assert_eq!(g.max[0], 255);
        assert_eq!(*g.max.last().unwrap(), 0);
        let grey_px: Vec<u8> = [128u8, 128, 128, 255].repeat(96 * 48);
        g.merge(&grid(&grey_px, 96, 48));
        assert_eq!(g.max[0], 255);
        assert_eq!(*g.max.last().unwrap(), 128);
        // The darkest stays the black frame's.
        assert_eq!(*g.min.last().unwrap(), 0);
    }

    #[test]
    fn the_colours_are_the_media_s_own() {
        // Half deep blue, a quarter cream, a quarter near black.
        let mut px = Vec::new();
        for i in 0..400 {
            let c: [u8; 3] = match i % 4 {
                0 | 1 => [40, 60, 220],
                2 => [245, 235, 210],
                _ => [12, 10, 30],
            };
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
        let c = colours(&px);
        assert_eq!(c.accent, [40, 60, 220]);
        assert_eq!(c.tint, [245, 235, 210]);
        assert_eq!(c.shade, [12, 10, 30]);
    }

    /// Cobalt's case: blue and cream, nothing dark by its lightness; the
    /// shade is the blue, not black.
    #[test]
    fn a_media_with_nothing_dark_takes_its_darkest_as_its_shade() {
        let mut px = Vec::new();
        for i in 0..400 {
            let c: [u8; 3] = if i % 4 == 0 {
                [245, 235, 210]
            } else {
                [35, 45, 200]
            };
            px.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
        let c = colours(&px);
        assert_eq!(c.shade, [35, 45, 200]);
        assert_eq!(c.tint, [245, 235, 210]);
    }

    #[test]
    fn a_manifest_reads_back_and_bad_ones_are_refused() {
        let pack = Pack {
            format: FORMAT,
            themes: vec![theme(1080, 1920, flat(40, 27, 48), GREYS)],
        };
        assert_eq!(Pack::read(&pack.write()).unwrap(), pack);
        let mut twice = pack.clone();
        twice.themes.push(twice.themes[0].clone());
        assert!(Pack::read(&twice.write()).is_err());
        let mut far = pack.clone();
        far.themes[0].focus = [1.5, 0.5];
        assert!(Pack::read(&far.write()).is_err());
        let mut path = pack.clone();
        path.themes[0].media.file = r"..\evil.exe".into();
        assert!(Pack::read(&path.write()).is_err());
        let mut later = pack;
        later.format = FORMAT + 1;
        assert!(Pack::read(&later.write()).is_err());
    }

    #[test]
    fn the_same_media_is_the_same_theme_however_it_is_read() {
        let bytes: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        let mut whole = Number::default();
        whole.take(&bytes);
        let mut parts = Number::default();
        for part in bytes.chunks(777) {
            parts.take(part);
        }
        assert_eq!(whole.id(), parts.id());
        let mut other = Number::default();
        other.take(&bytes[1..]);
        assert_ne!(whole.id(), other.id());
        // FNV-1a's own test vector, so an id never changes.
        let mut a = Number::default();
        a.take(b"a");
        assert_eq!(a.id(), "user-af63dc4c8601ec8c");
    }

    #[test]
    fn a_grid_turns_with_its_media() {
        // 3 across, 2 down:  1 2 3 / 4 5 6.
        let g = Grid {
            w: 3,
            h: 2,
            max: vec![1, 2, 3, 4, 5, 6],
            min: vec![0; 6],
        };
        let once = g.turned(1);
        assert_eq!((once.w, once.h), (2, 3));
        assert_eq!(once.max, [4, 1, 5, 2, 6, 3]);
        assert_eq!(g.turned(2).max, [6, 5, 4, 3, 2, 1]);
        assert_eq!(g.turned(3).max, [3, 6, 2, 5, 1, 4]);
        assert_eq!(once.turned(3), g);
        assert_eq!(g.turned(4), g);
    }

    #[test]
    fn a_name_is_one_line_and_not_too_long() {
        assert_eq!(named("  My\n  desk\t"), Some("My desk".into()));
        assert_eq!(named(" \n "), None);
        assert_eq!(named(&"m".repeat(90)).map(|n| n.len()), Some(NAME_MOST));
        assert_eq!(named("صورتي"), Some("صورتي".into()));
    }

    #[test]
    fn a_theme_is_named_in_the_language_or_else_in_english() {
        let mut t = theme(10, 10, flat(0, 1, 1), GREYS);
        assert_eq!(t.name_in("ar"), "Test");
        t.name.insert("ar".into(), "تجربة".into());
        assert_eq!(t.name_in("ar"), "تجربة");
    }
}
