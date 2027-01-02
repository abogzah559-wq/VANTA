//! Text: DirectWrite with the bundled fonts (`01` §6), on the type scale
//! (`02` §2).
//!
//! - [`Text`]: the fonts, and the layouts made with them, cached per
//!   (string, style, paragraph, width).
//! - [`TextLayout`]: one string laid out: its size, drawing, hit-testing,
//!   selection and glyph runs.
//!
//! The fonts — Inter for Latin and digits, IBM Plex Sans Arabic for
//! Arabic, JetBrains Mono for numbers — are read from the executable
//! through an in-memory font collection, so they are never installed into
//! Windows. A character none of them has falls back to Segoe UI Variable,
//! Segoe UI and Tahoma, then to the system's own fallback.
//!
//! The UI's typography (`03` F3.3) can set text in an installed family
//! instead ([`UiFont`]; numbers keep [`NUMBERS`], Arabic that family lacks
//! keeps [`ARABIC`]) and show Arabic-Indic digits ([`Digits`]); it changes
//! while the UI runs ([`Text::set_typography`]): layouts made after it use
//! it, so a view built again shows it.
//!
//! Positions in a string are UTF-8 byte offsets.
//!
//! `#![allow(unsafe_code)]`: DirectWrite has no safe wrapper.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use windows::core::{
    implement, ComObject, IUnknown, IUnknownImpl, Interface, Ref, Result, BOOL, PCWSTR,
};
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory5, IDWriteFontCollection1, IDWriteFontFace,
    IDWriteFontFace3, IDWriteFontFallback, IDWriteFontFile, IDWriteInMemoryFontFileLoader,
    IDWriteInlineObject, IDWriteLocalizedStrings, IDWritePixelSnapping_Impl, IDWriteTextFormat,
    IDWriteTextFormat1, IDWriteTextLayout, IDWriteTextLayout1, IDWriteTextRenderer,
    IDWriteTextRenderer_Impl, DWRITE_CLUSTER_METRICS, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_FONT_METRICS,
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STRETCH_SEMI_CONDENSED, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT, DWRITE_GLYPH_METRICS, DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION,
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM,
    DWRITE_MATRIX, DWRITE_MEASURING_MODE, DWRITE_OVERHANG_METRICS,
    DWRITE_READING_DIRECTION_LEFT_TO_RIGHT, DWRITE_READING_DIRECTION_RIGHT_TO_LEFT,
    DWRITE_STRIKETHROUGH, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING,
    DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TEXT_RANGE, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_UNDERLINE, DWRITE_UNICODE_RANGE,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::layout::{Direction, Leaf, Rect, Size};
use crate::surface::d2d;
use crate::tokens::typography::{self, Step};
use crate::tokens::Color;

/// The bundled font files (OFL; licences beside them in `fonts/`).
static INTER: &[u8] = include_bytes!("../fonts/inter/InterVariable.ttf");
static PLEX_ARABIC: [&[u8]; 4] = [
    include_bytes!("../fonts/ibm-plex-sans-arabic/IBMPlexSansArabic-Regular.ttf"),
    include_bytes!("../fonts/ibm-plex-sans-arabic/IBMPlexSansArabic-Medium.ttf"),
    include_bytes!("../fonts/ibm-plex-sans-arabic/IBMPlexSansArabic-SemiBold.ttf"),
    include_bytes!("../fonts/ibm-plex-sans-arabic/IBMPlexSansArabic-Bold.ttf"),
];
static MONO: &[u8] = include_bytes!("../fonts/jetbrains-mono/JetBrainsMono[wght].ttf");

/// The bundled families, as DirectWrite names them.
pub const LATIN: &str = "Inter Variable Text";
pub const ARABIC: &str = "IBM Plex Sans Arabic";
pub const NUMBERS: &str = "JetBrains Mono";
/// Installed families tried, in order, for what the bundled ones lack.
pub const FALLBACK: [&str; 3] = ["Segoe UI Variable Text", "Segoe UI", "Tahoma"];

/// The Arabic blocks: drawn with [`ARABIC`] whatever the base font.
const ARABIC_BLOCKS: [(u32, u32); 6] = [
    (0x0600, 0x06FF),
    (0x0750, 0x077F),
    (0x0870, 0x089F),
    (0x08A0, 0x08FF),
    (0xFB50, 0xFDFF),
    (0xFE70, 0xFEFF),
];

/// Whether `c` is in an Arabic block.
pub fn is_arabic(c: char) -> bool {
    let c = u32::from(c);
    ARABIC_BLOCKS.iter().any(|&(a, b)| (a..=b).contains(&c))
}

/// The direction of a string the user or the system wrote (an app name, a
/// file name): that of its first strong letter, else `ui`. Strings from
/// the locales take the UI's direction instead.
pub fn content_direction(text: &str, ui: Direction) -> Direction {
    for c in text.chars() {
        if is_right_to_left(c) {
            return Direction::Rtl;
        }
        if c.is_alphabetic() {
            return Direction::Ltr;
        }
    }
    ui
}

/// The direction of a menu's or a list's line, which may hold the UI's own
/// words or a name (an app's, a window's, a device's): from left to right
/// that of its first strong letter; from right to left also `ui`'s when it
/// holds any letter of a right-to-left script, since the UI's own words may
/// start with a Latin name.
pub fn label_direction(text: &str, ui: Direction) -> Direction {
    if ui == Direction::Rtl && text.chars().any(is_right_to_left) {
        return ui;
    }
    content_direction(text, ui)
}

/// How such a line is set: in its own direction, at the UI's start edge.
pub fn label_para(text: &str, ui: Direction) -> Para {
    let own = label_direction(text, ui);
    let para = Para::new(own).single_line();
    if own == ui {
        para
    } else {
        para.align(TextAlign::End)
    }
}

/// A title as Windows draws it in a window's frame, the taskbar and the
/// task switcher: those draw text left to right whatever it holds, so a
/// title that starts right to left (its first letter's script, as Unicode
/// finds a paragraph's direction) is embedded right to left (RLE … PDF).
pub fn window_title(title: &str) -> String {
    let rtl = title
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(is_right_to_left);
    if rtl {
        format!("\u{202b}{title}\u{202c}")
    } else {
        title.to_owned()
    }
}

/// Letters of the right-to-left scripts (Hebrew, Arabic, Syriac, Thaana,
/// N'Ko, Samaritan, Mandaic and their presentation forms).
fn is_right_to_left(c: char) -> bool {
    let c = u32::from(c);
    let letter = |c| char::from_u32(c).is_some_and(char::is_alphabetic);
    ((0x0590..=0x08FF).contains(&c)
        || (0xFB1D..=0xFDFF).contains(&c)
        || (0xFE70..=0xFEFF).contains(&c)
        || (0x10800..=0x10FFF).contains(&c)
        || (0x1E800..=0x1EFFF).contains(&c))
        && letter(c)
}

/// A step of the type scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Display,
    Title,
    Body,
    BodyStrong,
    Caption,
    Micro,
}

/// How a string looks: its step, and whether it is a number that changes
/// (drawn with tabular figures in [`NUMBERS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Style {
    pub role: Role,
    pub number: bool,
}

impl Style {
    pub const DISPLAY: Self = Self::of(Role::Display);
    pub const TITLE: Self = Self::of(Role::Title);
    pub const BODY: Self = Self::of(Role::Body);
    pub const BODY_STRONG: Self = Self::of(Role::BodyStrong);
    pub const CAPTION: Self = Self::of(Role::Caption);
    pub const MICRO: Self = Self::of(Role::Micro);

    const fn of(role: Role) -> Self {
        Self {
            role,
            number: false,
        }
    }

    /// The same step, for a number that changes.
    pub const fn number(self) -> Self {
        Self {
            number: true,
            ..self
        }
    }

    pub const fn step(self) -> Step {
        match self.role {
            Role::Display => typography::DISPLAY,
            Role::Title => typography::TITLE,
            Role::Body => typography::BODY,
            Role::BodyStrong => typography::BODY_STRONG,
            Role::Caption => typography::CAPTION,
            Role::Micro => typography::MICRO,
        }
    }
}

/// Where lines sit across the width: from the start edge (the right one
/// right-to-left), centred, or at the end edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextAlign {
    #[default]
    Start,
    Center,
    End,
}

/// Lines break at the width, or the text is one line cut with an
/// ellipsis where it does not fit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wrap {
    #[default]
    Words,
    None,
}

/// Which digits are shown (`02` §2: a UI setting, Latin by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Digits {
    /// As the UI's setting ([`Text::set_typography`]).
    #[default]
    Ui,
    Latin,
    /// Where Windows' "Context" native digits are: after right-to-left
    /// letters, or before any letter in a right-to-left paragraph. Digits
    /// in or after Latin text stay Latin (product names, versions).
    ArabicIndic,
}

/// The font the UI's text is set in (`01` §6, General → Typography).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum UiFont {
    /// The bundled fonts.
    #[default]
    Bundled,
    /// An installed family, by name ([`Fonts::installed`]).
    Installed(String),
}

/// An installed family text is set in: its name, its vertical metrics,
/// and whether it has Arabic letters (else Arabic keeps [`ARABIC`]).
struct Chosen {
    family: String,
    vertical: Vertical,
    arabic: bool,
}

/// How a string is set as a paragraph.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Para {
    pub direction: Direction,
    pub align: TextAlign,
    pub wrap: Wrap,
    /// With [`Wrap::Words`]: at most this many lines, the last cut with an
    /// ellipsis (0: no limit).
    pub max_lines: u32,
    pub digits: Digits,
    /// A line through it (a to-do that is done).
    pub struck: bool,
}

impl Para {
    pub fn new(direction: Direction) -> Self {
        Self {
            direction,
            ..Self::default()
        }
    }

    pub fn align(self, align: TextAlign) -> Self {
        Self { align, ..self }
    }

    /// One line, cut with an ellipsis where it does not fit.
    pub fn single_line(self) -> Self {
        Self {
            wrap: Wrap::None,
            ..self
        }
    }

    pub fn max_lines(self, max_lines: u32) -> Self {
        Self {
            wrap: Wrap::Words,
            max_lines,
            ..self
        }
    }

    pub fn digits(self, digits: Digits) -> Self {
        Self { digits, ..self }
    }

    /// With a line through it.
    pub fn struck(self) -> Self {
        Self {
            struck: true,
            ..self
        }
    }
}

/// The width to lay text out at to draw it in a frame `frame` wide when it
/// measured `measured` wide. Pixel snapping can make a frame up to a pixel
/// narrower than what it holds: then the measured width is kept, so the
/// lines break where they were measured (the text may reach less than a
/// pixel past the frame). A frame narrower than that gets the text laid
/// out again at its own width: wrapped again, or cut with an ellipsis.
pub fn draw_width(measured: f32, frame: f32, scale: f32) -> f32 {
    if frame + 1.0 / scale >= measured {
        frame.max(measured)
    } else {
        frame
    }
}

/// Vertical metrics of a family, in ems.
#[derive(Clone, Copy, Debug)]
struct Vertical {
    ascent: f32,
    descent: f32,
    /// How tall its capitals (and figures) stand.
    cap: f32,
}

/// The bundled fonts and the fallback chain after them.
pub struct Fonts {
    factory: IDWriteFactory5,
    loader: IDWriteInMemoryFontFileLoader,
    collection: IDWriteFontCollection1,
    /// The installed fonts.
    system: IDWriteFontCollection1,
    fallback: IDWriteFontFallback,
    /// [`LATIN`], [`ARABIC`], [`NUMBERS`].
    vertical: [Vertical; 3],
    /// The advances of [`ARABIC`]'s Arabic-Indic digits, in ems, per
    /// weight of [`ARABIC_WEIGHTS`]: it has no tabular ones.
    indic: [[f32; 10]; 4],
    check: Rc<BundledCheck>,
}

/// The weights [`ARABIC`] comes in.
const ARABIC_WEIGHTS: [u16; 4] = [400, 500, 600, 700];

/// Owns the bundled fonts' bytes for DirectWrite. They are static, so it
/// holds nothing; being an owner keeps DirectWrite from copying them.
#[implement]
struct Static;

impl Fonts {
    pub fn new() -> Result<Self> {
        // SAFETY: DirectWrite calls; every font file points at static
        // bytes that outlive it.
        unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let loader = factory.CreateInMemoryFontFileLoader()?;
            factory.RegisterFontFileLoader(&loader)?;
            let fonts = Self::load(factory.clone(), loader.clone());
            if fonts.is_err() {
                let _ = factory.UnregisterFontFileLoader(&loader);
            }
            fonts
        }
    }

    /// # Safety
    /// `loader` is registered with `factory`.
    unsafe fn load(
        factory: IDWriteFactory5,
        loader: IDWriteInMemoryFontFileLoader,
    ) -> Result<Self> {
        // SAFETY: as `new`; the caller registered the loader.
        unsafe {
            let owner: IUnknown = Static.into();
            let builder = factory.CreateFontSetBuilder()?;
            for bytes in [INTER, MONO].into_iter().chain(PLEX_ARABIC) {
                let file: IDWriteFontFile = loader.CreateInMemoryFontFileReference(
                    &factory,
                    bytes.as_ptr().cast(),
                    bytes.len() as u32,
                    &owner,
                )?;
                builder.AddFontFile(&file)?;
            }
            let collection = factory.CreateFontCollectionFromFontSet(&builder.CreateFontSet()?)?;

            let mut system: Option<IDWriteFontCollection1> = None;
            factory.GetSystemFontCollection(false, &mut system, false)?;
            let system = system.ok_or_else(windows::core::Error::empty)?;
            let chain = factory.CreateFontFallbackBuilder()?;
            let arabic: Vec<DWRITE_UNICODE_RANGE> = ARABIC_BLOCKS
                .iter()
                .map(|&(first, last)| DWRITE_UNICODE_RANGE { first, last })
                .collect();
            let names =
                |families: &[&str]| -> Vec<Vec<u16>> { families.iter().map(|f| wide(f)).collect() };
            let pointers = |names: &[Vec<u16>]| -> Vec<*const u16> {
                names.iter().map(|n| n.as_ptr()).collect()
            };
            let ours = names(&[ARABIC]);
            chain.AddMapping(
                &arabic,
                &pointers(&ours),
                &collection,
                PCWSTR::null(),
                PCWSTR::null(),
                1.0,
            )?;
            let installed = names(&FALLBACK);
            let everything = [DWRITE_UNICODE_RANGE {
                first: 0,
                last: 0x10FFFF,
            }];
            chain.AddMapping(
                &everything,
                &pointers(&installed),
                &system,
                PCWSTR::null(),
                PCWSTR::null(),
                1.0,
            )?;
            chain.AddMappings(&factory.GetSystemFontFallback()?)?;
            let fallback = chain.CreateFontFallback()?;

            let vertical = [
                vertical(&collection, LATIN)?,
                vertical(&collection, ARABIC)?,
                vertical(&collection, NUMBERS)?,
            ];
            let mut indic = [[0.0; 10]; 4];
            for (advances, weight) in indic.iter_mut().zip(ARABIC_WEIGHTS) {
                *advances = indic_advances(&collection, weight)?;
            }
            let check = Rc::new(BundledCheck {
                loader: loader.cast()?,
            });
            Ok(Self {
                factory,
                loader,
                collection,
                system,
                fallback,
                vertical,
                indic,
                check,
            })
        }
    }

    /// The families in the bundled collection.
    pub fn families(&self) -> Vec<String> {
        family_names(&self.collection)
    }

    /// The installed families, by name, sorted, the user's own included.
    pub fn installed(&self) -> Vec<String> {
        let mut names = family_names(&self.system);
        names.sort_by_key(|n| n.to_lowercase());
        names.dedup();
        names
    }

    /// The installed Thmanyah family text is best set in: its sans, else
    /// its text cut, else any (0.1.0's order).
    pub fn thmanyah(&self) -> Option<String> {
        let all: Vec<String> = self
            .installed()
            .into_iter()
            .filter(|n| n.to_lowercase().starts_with("thmanyah"))
            .collect();
        let has = |part: &str| {
            all.iter()
                .find(|n| n.to_lowercase().contains(part))
                .cloned()
        };
        has("sans")
            .or_else(|| has("text"))
            .or_else(|| all.first().cloned())
    }

    /// The installed family named `name` (any case), as the fonts name it.
    pub fn find_installed(&self, name: &str) -> Option<String> {
        let name = name.trim().to_lowercase();
        self.installed()
            .into_iter()
            .find(|n| n.to_lowercase() == name)
    }

    /// `family` of the installed fonts, ready to set text in.
    fn chosen(&self, family: &str) -> Result<Chosen> {
        // SAFETY: DirectWrite calls on the live system collection.
        unsafe {
            let vertical = vertical(&self.system, family)?;
            let name = wide(family);
            let (mut index, mut exists) = (0, BOOL(0));
            self.system
                .FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut exists)?;
            let font = self.system.GetFontFamily(index)?.GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT(400),
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )?;
            // A letter every Arabic font has.
            let arabic = font.HasCharacter(0x0639)?.as_bool();
            Ok(Chosen {
                family: family.to_owned(),
                vertical,
                arabic,
            })
        }
    }
}

impl Drop for Fonts {
    fn drop(&mut self) {
        // SAFETY: the loader was registered with this factory in `new`.
        let _ = unsafe { self.factory.UnregisterFontFileLoader(&self.loader) };
    }
}

/// `family`'s ascent and descent, from its regular face.
///
/// # Safety
/// DirectWrite calls on a live collection.
unsafe fn vertical(collection: &IDWriteFontCollection1, family: &str) -> Result<Vertical> {
    // SAFETY: the caller's.
    unsafe {
        let name = wide(family);
        let (mut index, mut exists) = (0, BOOL(0));
        collection.FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut exists)?;
        if !exists.as_bool() {
            let present = family_names(collection);
            return Err(windows::core::Error::new(
                windows::Win32::Foundation::E_FAIL,
                format!("font family {family} missing (present: {present:?})"),
            ));
        }
        let font = collection.GetFontFamily(index)?.GetFirstMatchingFont(
            DWRITE_FONT_WEIGHT(400),
            DWRITE_FONT_STRETCH_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
        )?;
        let mut m = DWRITE_FONT_METRICS::default();
        font.GetMetrics(&mut m);
        let em = f32::from(m.designUnitsPerEm);
        Ok(Vertical {
            ascent: f32::from(m.ascent) / em,
            descent: f32::from(m.descent) / em,
            cap: f32::from(m.capHeight) / em,
        })
    }
}

/// [`ARABIC`]'s advances for ٠ to ٩ at `weight`, in ems.
///
/// # Safety
/// DirectWrite calls on a live collection.
unsafe fn indic_advances(collection: &IDWriteFontCollection1, weight: u16) -> Result<[f32; 10]> {
    // SAFETY: the caller's; ten code points in, ten glyphs and metrics out.
    unsafe {
        let name = wide(ARABIC);
        let (mut index, mut exists) = (0, BOOL(0));
        collection.FindFamilyName(PCWSTR(name.as_ptr()), &mut index, &mut exists)?;
        let face = collection
            .GetFontFamily(index)?
            .GetFirstMatchingFont(
                DWRITE_FONT_WEIGHT(i32::from(weight)),
                DWRITE_FONT_STRETCH_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
            )?
            .CreateFontFace()?;
        let points: Vec<u32> = (0x0660..=0x0669).collect();
        let mut glyphs = [0u16; 10];
        face.GetGlyphIndices(points.as_ptr(), 10, glyphs.as_mut_ptr())?;
        let mut metrics = [DWRITE_GLYPH_METRICS::default(); 10];
        face.GetDesignGlyphMetrics(glyphs.as_ptr(), 10, metrics.as_mut_ptr(), false)?;
        let mut font = DWRITE_FONT_METRICS::default();
        face.GetMetrics(&mut font);
        let em = f32::from(font.designUnitsPerEm);
        Ok(metrics.map(|m| m.advanceWidth as f32 / em))
    }
}

/// The name of each family of `collection`.
fn family_names(collection: &IDWriteFontCollection1) -> Vec<String> {
    // SAFETY: reads from a live collection.
    unsafe {
        (0..collection.GetFontFamilyCount())
            .filter_map(|i| collection.GetFontFamily(i).ok())
            .filter_map(|f| f.GetFamilyNames().ok())
            .filter_map(|names| first_name(&names))
            .collect()
    }
}

/// The first of a set of localized names (DirectWrite lists en-us first
/// when it has it).
///
/// # Safety
/// `names` is live.
unsafe fn first_name(names: &IDWriteLocalizedStrings) -> Option<String> {
    // SAFETY: the caller's.
    unsafe {
        let (mut index, mut exists) = (0, BOOL(0));
        let en = wide("en-us");
        names
            .FindLocaleName(PCWSTR(en.as_ptr()), &mut index, &mut exists)
            .ok()?;
        if !exists.as_bool() {
            index = 0;
        }
        let len = names.GetStringLength(index).ok()?;
        let mut buffer = vec![0u16; len as usize + 1];
        names.GetString(index, &mut buffer).ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]))
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// What was made, kept for reuse: the newest generation, and the one
/// before it, dropped when the newest is full or has lasted
/// ([`GENERATION`], [`LASTS`]). A layout weighs 17 KB, and what changes with
/// the time, as a clock's text, is not asked for again.
struct Cache<K, V> {
    now: HashMap<K, V>,
    old: HashMap<K, V>,
    /// When the newest generation began.
    since: Instant,
}

/// Layouts per generation of a cache.
const GENERATION: usize = 256;
/// How long a generation takes in new layouts. What is shown keeps its own
/// layouts, whatever the cache lets go.
const LASTS: Duration = Duration::from_secs(60);

#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    style: Style,
    para: Para,
    /// The width's bits; infinite when unbounded.
    width: u32,
}

impl<K: Clone + Eq + Hash, V: Clone> Cache<K, V> {
    fn new(at: Instant) -> Self {
        Self {
            now: HashMap::new(),
            old: HashMap::new(),
            since: at,
        }
    }

    fn get(&mut self, key: &K, at: Instant) -> Option<V> {
        if let Some(made) = self.now.get(key) {
            return Some(made.clone());
        }
        let made = self.old.remove(key)?;
        self.put(key.clone(), made.clone(), at);
        Some(made)
    }

    fn put(&mut self, key: K, made: V, at: Instant) {
        if self.now.len() >= GENERATION || at.saturating_duration_since(self.since) >= LASTS {
            self.old = std::mem::take(&mut self.now);
            self.since = at;
        }
        self.now.insert(key, made);
    }

    fn len(&self) -> usize {
        self.now.len() + self.old.len()
    }
}

/// The fonts and the layouts made with them. One per UI thread.
pub struct Text {
    cache: RefCell<Cache<Key, Rc<TextLayout>>>,
    /// Per (role, number, right-to-left).
    formats: RefCell<HashMap<(Role, bool, bool), IDWriteTextFormat>>,
    /// [`Text::free`]'s layouts.
    free: RefCell<Cache<(String, FreeFont, Para), Rc<TextLayout>>>,
    made: Cell<u64>,
    fonts: Fonts,
    /// The installed family text is set in; `None`: the bundled fonts.
    chosen: RefCell<Option<Chosen>>,
    /// The UI's digits: [`Digits::Latin`] or [`Digits::ArabicIndic`].
    digits: Cell<Digits>,
}

impl Text {
    pub fn new() -> Result<Rc<Self>> {
        let now = Instant::now();
        Ok(Rc::new(Self {
            cache: RefCell::new(Cache::new(now)),
            formats: RefCell::default(),
            free: RefCell::new(Cache::new(now)),
            made: Cell::new(0),
            fonts: Fonts::new()?,
            chosen: RefCell::new(None),
            digits: Cell::new(Digits::Latin),
        }))
    }

    pub fn fonts(&self) -> &Fonts {
        &self.fonts
    }

    /// Sets the UI's font and digits ([`Digits::Ui`] is Latin); layouts
    /// made from now on use them. A family that is not installed is an
    /// error, and nothing changes. True when anything changed.
    pub fn set_typography(&self, font: &UiFont, digits: Digits) -> Result<bool> {
        let digits = match digits {
            Digits::Ui => Digits::Latin,
            d => d,
        };
        let chosen = match font {
            UiFont::Bundled => None,
            UiFont::Installed(family) => Some(self.fonts.chosen(family)?),
        };
        let same_font =
            self.chosen.borrow().as_ref().map(|c| &c.family) == chosen.as_ref().map(|c| &c.family);
        if same_font && self.digits.get() == digits {
            return Ok(false);
        }
        *self.chosen.borrow_mut() = chosen;
        self.digits.set(digits);
        self.formats.borrow_mut().clear();
        *self.cache.borrow_mut() = Cache::new(Instant::now());
        Ok(true)
    }

    /// Lets go of the layouts nothing shows: for when a window went, whose
    /// texts nobody asks for soon.
    pub fn forget(&self) {
        let now = Instant::now();
        *self.cache.borrow_mut() = Cache::new(now);
        *self.free.borrow_mut() = Cache::new(now);
    }

    /// The UI's font now.
    pub fn font(&self) -> UiFont {
        self.chosen
            .borrow()
            .as_ref()
            .map_or(UiFont::Bundled, |c| UiFont::Installed(c.family.clone()))
    }

    /// The UI's digits now: [`Digits::Latin`] or [`Digits::ArabicIndic`].
    pub fn digits(&self) -> Digits {
        self.digits.get()
    }

    /// `para` with its digits as they are drawn.
    fn resolved(&self, para: Para) -> Para {
        match para.digits {
            Digits::Ui => para.digits(self.digits.get()),
            _ => para,
        }
    }

    /// How many layouts were made (not found in the cache).
    pub fn layouts_made(&self) -> u64 {
        self.made.get()
    }

    /// How many layouts are kept for reuse.
    pub fn kept(&self) -> usize {
        self.cache.borrow().len() + self.free.borrow().len()
    }

    /// `text` laid out at most `width` wide (infinite: as wide as it is),
    /// from the cache when it was laid out the same way before.
    pub fn layout(
        &self,
        text: &str,
        style: Style,
        para: Para,
        width: f32,
    ) -> Result<Rc<TextLayout>> {
        let width = if width.is_finite() {
            width.max(0.0)
        } else {
            f32::INFINITY
        };
        let para = self.resolved(para);
        let key = Key {
            text: text.to_owned(),
            style,
            para,
            width: width.to_bits(),
        };
        let now = Instant::now();
        if let Some(layout) = self.cache.borrow_mut().get(&key, now) {
            return Ok(layout);
        }
        let layout = Rc::new(self.make(text, style, para, width)?);
        self.made.set(self.made.get() + 1);
        self.cache.borrow_mut().put(key, Rc::clone(&layout), now);
        Ok(layout)
    }

    /// The size `text` takes when it may be `width` wide (infinite: its
    /// natural size). Text that fits is measured once, whatever the width.
    pub fn measure(&self, text: &str, style: Style, para: Para, width: f32) -> Result<Size> {
        let natural = self.layout(text, style, para, f32::INFINITY)?.size();
        if natural.w <= width {
            return Ok(natural);
        }
        Ok(self.layout(text, style, para, width)?.size())
    }

    /// A layout-tree leaf measuring `text`.
    pub fn leaf(self: &Rc<Self>, text: impl Into<String>, style: Style, para: Para) -> Leaf {
        let me = Rc::clone(self);
        let text = text.into();
        Leaf::Measured(Rc::new(move |space: Size| {
            me.measure(&text, style, para, space.w)
                .unwrap_or(Size::ZERO)
        }))
    }

    fn format(&self, style: Style, rtl: bool) -> Result<IDWriteTextFormat> {
        let key = (style.role, style.number, rtl);
        if let Some(format) = self.formats.borrow().get(&key) {
            return Ok(format.clone());
        }
        let step = style.step();
        let chosen = self.chosen.borrow();
        let (family, collection) = match chosen.as_ref() {
            Some(c) if !style.number => (c.family.as_str(), &self.fonts.system),
            _ => (
                if style.number { NUMBERS } else { LATIN },
                &self.fonts.collection,
            ),
        };
        let family = wide(family);
        let locale = wide(if rtl { "ar" } else { "en-us" });
        // SAFETY: DirectWrite calls with live, NUL-terminated names.
        let format = unsafe {
            let format = self.fonts.factory.CreateTextFormat(
                PCWSTR(family.as_ptr()),
                collection,
                DWRITE_FONT_WEIGHT(i32::from(step.weight)),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                step.size,
                PCWSTR(locale.as_ptr()),
            )?;
            format
                .cast::<IDWriteTextFormat1>()?
                .SetFontFallback(&self.fonts.fallback)?;
            format
        };
        self.formats.borrow_mut().insert(key, format.clone());
        Ok(format)
    }

    fn make(&self, text: &str, style: Style, para: Para, width: f32) -> Result<TextLayout> {
        let para = self.resolved(para);
        // One line is one line, whatever another program put in its
        // window's title.
        let flat;
        let text = if para.wrap == Wrap::None && text.contains(breaks) {
            flat = text.replace(breaks, " ");
            &flat
        } else {
            text
        };
        let shown = Shown::new(text, para.digits, para.direction == Direction::Rtl);
        self.lay(text, shown, style, para, width)
    }

    fn lay(
        &self,
        text: &str,
        shown: Shown,
        style: Style,
        para: Para,
        width: f32,
    ) -> Result<TextLayout> {
        let rtl = para.direction == Direction::Rtl;
        let utf16: Vec<u16> = shown.text.encode_utf16().collect();
        let shown_text = &shown.text;

        let step = style.step();
        let arabic = shown_text.chars().any(is_arabic);
        let line = if arabic {
            step.line * typography::ARABIC_LINE
        } else {
            step.line
        };
        let v = match self.chosen.borrow().as_ref() {
            Some(c) if !style.number && (c.arabic || !arabic) => c.vertical,
            _ => {
                self.fonts.vertical[if arabic {
                    1
                } else if style.number {
                    2
                } else {
                    0
                }]
            }
        };
        let content = (v.ascent + v.descent) * step.size;
        let baseline = (line - content) / 2.0 + v.ascent * step.size;
        let max_height = match (para.wrap, para.max_lines) {
            (Wrap::Words, n) if n > 0 => n as f32 * line,
            _ => f32::MAX,
        };
        let max_width = if width.is_finite() { width } else { f32::MAX };
        let all = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: utf16.len() as u32,
        };

        let format = self.format(style, rtl)?;
        let factory = &self.fonts.factory;
        // SAFETY: DirectWrite calls on objects made here.
        let layout = unsafe {
            let layout = factory.CreateTextLayout(&utf16, &format, max_width, max_height)?;
            layout.SetReadingDirection(if rtl {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            layout.SetTextAlignment(match para.align {
                TextAlign::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            layout.SetWordWrapping(match para.wrap {
                Wrap::Words => DWRITE_WORD_WRAPPING_WRAP,
                Wrap::None => DWRITE_WORD_WRAPPING_NO_WRAP,
            })?;
            if para.wrap == Wrap::None || para.max_lines > 0 {
                let sign = factory.CreateEllipsisTrimmingSign(&layout)?;
                let trimming = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                layout.SetTrimming(&trimming, &sign)?;
            }
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, baseline)?;
            if para.struck {
                layout.SetStrikethrough(true, all)?;
            }
            if style.number {
                let typography = factory.CreateTypography()?;
                typography.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })?;
                layout.SetTypography(&typography, all)?;
                // [`ARABIC`] has no tabular Arabic-Indic digits: each is
                // centred in a cell as wide as the widest.
                let weight = ARABIC_WEIGHTS
                    .iter()
                    .position(|&w| w >= step.weight)
                    .unwrap_or(ARABIC_WEIGHTS.len() - 1);
                let advances = self.fonts.indic[weight];
                let cell = advances.iter().fold(0.0f32, |a, &b| a.max(b));
                let spaced = layout.cast::<IDWriteTextLayout1>()?;
                let mut at = 0u32;
                for c in shown_text.chars() {
                    let d = u32::from(c).wrapping_sub(0x0660);
                    if d < 10 {
                        let pad = (cell - advances[d as usize]) * step.size / 2.0;
                        let one = DWRITE_TEXT_RANGE {
                            startPosition: at,
                            length: 1,
                        };
                        spaced.SetCharacterSpacing(pad, pad, 0.0, one)?;
                    }
                    at += c.len_utf16() as u32;
                }
            }
            if step.tracking > 0.0 {
                // Latin only: Arabic letters are joined, never spaced.
                let spaced = layout.cast::<IDWriteTextLayout1>()?;
                for range in latin_ranges(shown_text) {
                    spaced.SetCharacterSpacing(0.0, step.tracking * step.size, 0.0, range)?;
                }
            }
            layout
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a live layout.
        unsafe {
            layout.GetMetrics(&mut m)?;
            if !width.is_finite() {
                // Laid out unbounded, it is as wide as its widest line:
                // lines then sit where they should for drawing and
                // hit-testing (right-aligned right-to-left), and break
                // where they did.
                layout.SetMaxWidth(m.width)?;
            }
        }
        let shown_lines = if para.max_lines > 0 {
            m.lineCount.min(para.max_lines)
        } else {
            m.lineCount
        };
        Ok(TextLayout {
            layout,
            text: text.to_owned(),
            shown,
            size: Size::new(m.width, shown_lines as f32 * line),
            lines: shown_lines,
            all_lines: m.lineCount,
            line,
            cap: v.cap * step.size,
            bundled: Rc::clone(&self.fonts.check),
        })
    }

    /// `text` set on one line in `font`, outside the type scale (`04` S2's
    /// clock), from a cache of its own. An installed family that is not
    /// there is an error: the caller chooses what to set it in instead.
    pub fn free(&self, text: &str, font: &FreeFont, para: Para) -> Result<Rc<TextLayout>> {
        let para = self.resolved(para);
        let key = (text.to_owned(), font.clone(), para);
        let now = Instant::now();
        if let Some(layout) = self.free.borrow_mut().get(&key, now) {
            return Ok(layout);
        }
        let shown = Shown::new(text, para.digits, para.direction == Direction::Rtl);
        let layout = Rc::new(self.lay_free(text, shown, font, para)?);
        self.made.set(self.made.get() + 1);
        self.free.borrow_mut().put(key, Rc::clone(&layout), now);
        Ok(layout)
    }

    fn lay_free(
        &self,
        text: &str,
        shown: Shown,
        font: &FreeFont,
        para: Para,
    ) -> Result<TextLayout> {
        let rtl = para.direction == Direction::Rtl;
        let utf16: Vec<u16> = shown.text.encode_utf16().collect();
        let size = font.size();
        let (family, collection) = match font.family.as_deref() {
            Some(name) => (name, &self.fonts.system),
            None => (LATIN, &self.fonts.collection),
        };
        // SAFETY: DirectWrite reads of a live collection.
        let v = unsafe { vertical(collection, family)? };
        let arabic = shown.text.chars().any(is_arabic);
        // An Arabic run is drawn in [`ARABIC`] (the fallback): the line
        // holds it too.
        let v = if arabic {
            let a = self.fonts.vertical[1];
            Vertical {
                ascent: v.ascent.max(a.ascent),
                descent: v.descent.max(a.descent),
                cap: v.cap,
            }
        } else {
            v
        };
        let line = (v.ascent + v.descent) * size;
        let baseline = v.ascent * size;
        let name = wide(family);
        let locale = wide(if rtl { "ar" } else { "en-us" });
        let factory = &self.fonts.factory;
        let all = DWRITE_TEXT_RANGE {
            startPosition: 0,
            length: utf16.len() as u32,
        };
        // SAFETY: DirectWrite calls on objects made here, with live,
        // NUL-terminated names.
        let layout = unsafe {
            let format = factory.CreateTextFormat(
                PCWSTR(name.as_ptr()),
                collection,
                DWRITE_FONT_WEIGHT(i32::from(font.weight)),
                DWRITE_FONT_STYLE_NORMAL,
                if font.narrow {
                    DWRITE_FONT_STRETCH_SEMI_CONDENSED
                } else {
                    DWRITE_FONT_STRETCH_NORMAL
                },
                size,
                PCWSTR(locale.as_ptr()),
            )?;
            format
                .cast::<IDWriteTextFormat1>()?
                .SetFontFallback(&self.fonts.fallback)?;
            let layout = factory.CreateTextLayout(&utf16, &format, f32::MAX, f32::MAX)?;
            layout.SetReadingDirection(if rtl {
                DWRITE_READING_DIRECTION_RIGHT_TO_LEFT
            } else {
                DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
            })?;
            layout.SetTextAlignment(match para.align {
                TextAlign::Start => DWRITE_TEXT_ALIGNMENT_LEADING,
                TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                TextAlign::End => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            layout.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, baseline)?;
            if font.tabular {
                let typography = factory.CreateTypography()?;
                typography.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                })?;
                layout.SetTypography(&typography, all)?;
            }
            layout
        };
        let mut m = DWRITE_TEXT_METRICS::default();
        // SAFETY: a live layout.
        unsafe {
            layout.GetMetrics(&mut m)?;
            layout.SetMaxWidth(m.width)?;
        }
        Ok(TextLayout {
            layout,
            text: text.to_owned(),
            shown,
            size: Size::new(m.width, line),
            lines: 1,
            all_lines: m.lineCount,
            line,
            cap: v.cap * size,
            bundled: Rc::clone(&self.fonts.check),
        })
    }
}

/// A font outside the type scale ([`Text::free`]).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FreeFont {
    /// An installed family; `None`: the bundled fonts.
    pub family: Option<String>,
    /// Its size's bits, DIPs.
    size: u32,
    /// 100 to 900.
    pub weight: u16,
    /// Every figure as wide as the others.
    pub tabular: bool,
    /// The family's semi-condensed width, where it has one.
    pub narrow: bool,
}

impl FreeFont {
    pub fn new(family: Option<&str>, size: f32, weight: u16, tabular: bool) -> Self {
        Self {
            family: family.map(str::to_owned),
            size: size.max(1.0).to_bits(),
            weight: weight.clamp(100, 900),
            tabular,
            narrow: false,
        }
    }

    /// The family's semi-condensed width, where it has one.
    pub fn narrow(mut self) -> Self {
        self.narrow = true;
        self
    }

    /// DIPs.
    pub fn size(&self) -> f32 {
        f32::from_bits(self.size)
    }
}

/// Whether a line ends at `c`.
fn breaks(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// `c`, a Latin digit as its Arabic-Indic twin.
fn indic(c: char) -> char {
    if c.is_ascii_digit() {
        char::from_u32(0x0660 + u32::from(c) - 0x30).unwrap_or(c)
    } else {
        c
    }
}

/// Zero-width bidi controls: left-to-right and right-to-left mark,
/// left-to-right embedding, pop directional formatting.
const LRM: char = '\u{200E}';
const RLM: char = '\u{200F}';
const LRE: char = '\u{202A}';
const PDF: char = '\u{202C}';

/// The string DirectWrite lays out for one we were given, and how their
/// positions match.
///
/// DirectWrite's layout draws a European number with the digits of the
/// user's region when the region's digit setting is "context" (Arabic
/// regions, by default) and the number follows right-to-left letters or
/// opens a right-to-left paragraph; the layout has no switch for it, but
/// keeps digits inside a left-to-right embedding Latin. So with Latin
/// digits each such number is written `RLM LRE number PDF RLM`: the
/// embedding keeps its digits Latin, and the marks make it act on its
/// neighbours as it did (Unicode bidi: a number in right-to-left context
/// counts as right-to-left for what is around it), except that a Latin
/// letter right after it is not separated from it. The number spans what
/// the bidi algorithm joins to it: separators between digits, and after a
/// letter that is not Arabic, terminators such as `%` at either end. A
/// bidi mark counts as the letter it stands for (an LRM as a Latin one), as
/// it does for the bidi algorithm; Windows' digits pass over it and follow
/// the letter before it, so a number after an LRM that follows right-to-left
/// letters is written `LRE number PDF`: Latin digits, the rest as it was.
/// Arabic-Indic digits are written as such.
///
/// Numbers that say one thing together read from the left in every
/// direction: a size ("1920 × 1080"), a part of a whole ("12 / 32"), a
/// range ("1–50"), a number with hyphens ("12-31"). Right to left the bidi
/// algorithm puts them the other way round, and 1920 × 1080 says 1080 ×
/// 1920: such a group is one number here ([`number_end`]), in Arabic-Indic
/// digits too.
struct Shown {
    text: String,
    /// Per UTF-16 unit of `text`, then one past the end: the byte offset
    /// in the given string (a control has the offset of what follows it).
    to8: Vec<u32>,
    /// Per character of the given string, then its end: its byte offset
    /// and its first UTF-16 unit in `text`.
    starts: Vec<(u32, u32)>,
}

/// What the last letter makes of a number that follows.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    /// Latin: digits stay as written.
    Ltr,
    /// A right-to-left paragraph's start, or a letter of a right-to-left
    /// script other than Arabic: a European number.
    Rtl,
    /// An Arabic letter: an Arabic number.
    Arabic,
}

impl Context {
    /// The context a bidi mark sets: an LRM a Latin letter's, an RLM a
    /// right-to-left one's, an ALM an Arabic one's.
    fn of_mark(c: char) -> Option<Self> {
        match c {
            '\u{200E}' => Some(Self::Ltr),
            '\u{200F}' => Some(Self::Rtl),
            '\u{061C}' => Some(Self::Arabic),
            _ => None,
        }
    }
}

impl Shown {
    fn new(given: &str, digits: Digits, rtl: bool) -> Self {
        let chars: Vec<(usize, char)> = given.char_indices().collect();
        let mut shown = Self {
            text: String::with_capacity(given.len() + 8),
            to8: Vec::with_capacity(given.len() + 1),
            starts: Vec::with_capacity(given.len() + 1),
        };
        let mut context = if rtl { Context::Rtl } else { Context::Ltr };
        // What Windows' digits follow: the last letter, marks passed over.
        let mut letter = context;
        let mut i = 0;
        while i < chars.len() {
            let (at, c) = chars[i];
            // Arabic-Indic digits as Windows' "Context" native digits:
            // where the last letter is right to left (before any, where
            // the paragraph is). In or after Latin text they stay Latin:
            // "MX250", "Windows 11".
            let native = digits == Digits::ArabicIndic && letter != Context::Ltr;
            if native || context != Context::Ltr || letter != Context::Ltr {
                // Arabic-Indic digits need nothing around a number alone.
                let end = number_end(&chars, i, context == Context::Rtl && !native)
                    .filter(|&end| !native || (i..end).any(|k| joint(&chars, k).is_some()));
                if let Some(end) = end {
                    let after = chars.get(end).map_or(given.len(), |&(b, _)| b);
                    // After an LRM the number is left to right already:
                    // the embedding alone, no marks.
                    let marks = context != Context::Ltr;
                    if marks {
                        shown.control(RLM, at);
                    }
                    shown.control(LRE, at);
                    // Between Arabic-Indic digits what joins them would
                    // still turn them round: it is made left to right.
                    let mut joined = None;
                    for (k, &(b, d)) in chars.iter().enumerate().take(end).skip(i) {
                        if native && joined.is_none() {
                            joined = joint(&chars, k);
                            if joined.is_some() {
                                shown.control(LRM, b);
                            }
                        }
                        if joined == Some(k) {
                            shown.control(LRM, b);
                            joined = None;
                        }
                        shown.char(b, if native { indic(d) } else { d });
                    }
                    shown.control(PDF, after);
                    // A letter right after the number joins it as it is
                    // (as in "144Hz"): no mark between them.
                    if marks
                        && !chars
                            .get(end)
                            .is_some_and(|&(_, c)| c.is_alphabetic() && !is_right_to_left(c))
                    {
                        shown.control(RLM, after);
                    }
                    i = end;
                    continue;
                }
            }
            shown.char(at, if native { indic(c) } else { c });
            if c.is_alphabetic() {
                context = if is_arabic(c) {
                    Context::Arabic
                } else if is_right_to_left(c) {
                    Context::Rtl
                } else {
                    Context::Ltr
                };
                letter = context;
            } else if let Some(k) = Context::of_mark(c) {
                context = k;
            }
            i += 1;
        }
        shown
            .starts
            .push((given.len() as u32, shown.to8.len() as u32));
        shown.to8.push(given.len() as u32);
        shown
    }

    fn char(&mut self, at: usize, c: char) {
        self.starts.push((at as u32, self.to8.len() as u32));
        self.text.push(c);
        self.to8
            .extend(std::iter::repeat_n(at as u32, c.len_utf16()));
    }

    /// A control character that stands before the character at `at`.
    fn control(&mut self, c: char, at: usize) {
        self.text.push(c);
        self.to8.push(at as u32);
    }

    /// The first UTF-16 unit of the character at byte `index`.
    fn to16(&self, index: usize) -> u32 {
        let i = self.starts.partition_point(|&(b, _)| (b as usize) < index);
        self.starts[i.min(self.starts.len() - 1)].1
    }

    /// The byte offset of UTF-16 unit `position`.
    fn to8(&self, position: u32) -> usize {
        self.to8[(position as usize).min(self.to8.len() - 1)] as usize
    }
}

/// Where what joins the number before `chars[k]` to one after it ends: the
/// "×" of a size or the "/" of a part of a whole, close to both or with a
/// space at either side, and the dash of a range, close to both (with
/// spaces it parts two sayings).
fn joint(chars: &[(usize, char)], k: usize) -> Option<usize> {
    let at = |k: usize| chars.get(k).map(|&(_, c)| c);
    let digit = |k: usize| at(k).is_some_and(|c| c.is_ascii_digit());
    let space = |k: usize| matches!(at(k), Some(' ' | '\u{A0}' | '\u{202F}'));
    if k == 0 || !digit(k - 1) {
        return None;
    }
    let (sign, end) = if space(k) && space(k + 2) {
        (k + 1, k + 3)
    } else {
        (k, k + 1)
    };
    let joins = match at(sign)? {
        '×' | '/' => true,
        '-' | '\u{2010}'..='\u{2014}' | '\u{2212}' => sign == k,
        _ => false,
    };
    (joins && digit(end)).then_some(end)
}

/// Where the number starting at `chars[start]` ends (exclusive), if one
/// starts there: digits, with single separators between them, more of them
/// that it is one saying with ([`joint`]), and when `european`, terminators
/// such as `%` at either end (Unicode bidi rules W4 and W5).
fn number_end(chars: &[(usize, char)], start: usize, european: bool) -> Option<usize> {
    let n = chars.len();
    let digit = |k: usize| k < n && chars[k].1.is_ascii_digit();
    let terminators = |mut k: usize| {
        while k < n && european && is_terminator(chars[k].1) {
            k += 1;
        }
        k
    };
    let mut k = terminators(start);
    if !digit(k) {
        return None;
    }
    loop {
        while digit(k) {
            k += 1;
        }
        if k < n && is_separator(chars[k].1, european) && digit(k + 1) {
            k += 1;
        } else if let Some(next) = joint(chars, k) {
            k = next;
        } else {
            break;
        }
    }
    Some(terminators(k))
}

/// Bidi class ET: what follows or precedes a European number.
fn is_terminator(c: char) -> bool {
    matches!(c, '#' | '$' | '%' | '\u{A2}'..='\u{A5}' | '\u{B0}' | '\u{B1}' | '\u{066A}'
        | '\u{2030}'..='\u{2034}' | '\u{20A0}'..='\u{20CF}')
}

/// Bidi classes CS (any number) and ES (European numbers only).
fn is_separator(c: char, european: bool) -> bool {
    matches!(
        c,
        ',' | '.' | '/' | ':' | '\u{A0}' | '\u{060C}' | '\u{202F}' | '\u{2044}'
    ) || (european && matches!(c, '+' | '-' | '\u{2212}'))
}

/// Bidi controls added around numbers.
fn is_control(c: char) -> bool {
    matches!(c, RLM | LRE | PDF)
}

/// UTF-16 ranges of `text` with no Arabic letter (nor control).
fn latin_ranges(text: &str) -> Vec<DWRITE_TEXT_RANGE> {
    ranges_of(text, |c| !is_arabic(c) && !is_control(c))
}

/// UTF-16 ranges of the characters of `text` that `keep` keeps.
fn ranges_of(text: &str, keep: impl Fn(char) -> bool) -> Vec<DWRITE_TEXT_RANGE> {
    let mut ranges: Vec<DWRITE_TEXT_RANGE> = Vec::new();
    let mut at = 0u32;
    for c in text.chars() {
        let n = c.len_utf16() as u32;
        if keep(c) {
            match ranges.last_mut() {
                Some(r) if r.startPosition + r.length == at => r.length += n,
                _ => ranges.push(DWRITE_TEXT_RANGE {
                    startPosition: at,
                    length: n,
                }),
            }
        }
        at += n;
    }
    ranges
}

/// Tells glyph runs in the bundled fonts from installed ones.
struct BundledCheck {
    loader: IUnknown,
}

impl BundledCheck {
    fn of(&self, face: &IDWriteFontFace) -> bool {
        // SAFETY: reads from a live font face.
        unsafe {
            let mut count = 0;
            if face.GetFiles(&mut count, None).is_err() || count == 0 {
                return false;
            }
            let mut files = vec![None; count as usize];
            if face.GetFiles(&mut count, Some(files.as_mut_ptr())).is_err() {
                return false;
            }
            files.iter().flatten().all(|file: &IDWriteFontFile| {
                file.GetLoader()
                    .ok()
                    .and_then(|l| l.cast::<IUnknown>().ok())
                    .as_ref()
                    == Some(&self.loader)
            })
        }
    }
}

/// Where a point falls in a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    /// The character's byte offset.
    pub index: usize,
    /// The point is on the character's trailing half: the caret goes
    /// after it.
    pub trailing: bool,
    /// The point is on the text, not beside it.
    pub inside: bool,
}

/// One run of glyphs in one font at one bidi level, as drawn.
#[derive(Clone, Debug)]
pub struct GlyphRun {
    pub family: String,
    /// In the bundled fonts, not an installed one.
    pub bundled: bool,
    pub size: f32,
    /// Odd: right-to-left.
    pub level: u32,
    pub glyphs: Vec<u16>,
    pub advances: Vec<f32>,
    /// The baseline origin: the run's left end left-to-right, its right
    /// end right-to-left.
    pub x: f32,
    pub y: f32,
    /// The characters drawn, as byte offsets.
    pub text: Range<usize>,
    /// Per character of `text` (UTF-16 units): its first glyph.
    pub clusters: Vec<u16>,
    /// The ellipsis that ends cut text (its `text` is empty).
    pub ellipsis: bool,
    face: IDWriteFontFace,
}

impl GlyphRun {
    pub fn advance(&self) -> f32 {
        self.advances.iter().sum()
    }

    /// The run's left and right ends.
    pub fn span(&self) -> (f32, f32) {
        if self.level % 2 == 1 {
            (self.x - self.advance(), self.x)
        } else {
            (self.x, self.x + self.advance())
        }
    }

    /// The font's own advance for each glyph at the run's size: before
    /// kerning and letter spacing.
    pub fn design_advances(&self) -> Vec<f32> {
        let mut font = DWRITE_FONT_METRICS::default();
        let mut glyphs = vec![DWRITE_GLYPH_METRICS::default(); self.glyphs.len()];
        // SAFETY: as many metrics out as glyphs in.
        unsafe {
            self.face.GetMetrics(&mut font);
            if self
                .face
                .GetDesignGlyphMetrics(
                    self.glyphs.as_ptr(),
                    self.glyphs.len() as u32,
                    glyphs.as_mut_ptr(),
                    false,
                )
                .is_err()
            {
                return Vec::new();
            }
        }
        let scale = self.size / f32::from(font.designUnitsPerEm);
        glyphs
            .iter()
            .map(|g| g.advanceWidth as f32 * scale)
            .collect()
    }

    /// The glyph the run's font has for `c` (0 when it has none).
    pub fn glyph_for(&self, c: char) -> u16 {
        let mut glyph = 0u16;
        let point = u32::from(c);
        // SAFETY: one code point in, one glyph index out.
        let _ = unsafe { self.face.GetGlyphIndices(&point, 1, &mut glyph) };
        glyph
    }
}

/// One string laid out.
pub struct TextLayout {
    layout: IDWriteTextLayout,
    text: String,
    shown: Shown,
    size: Size,
    lines: u32,
    /// How many it has, those cut off included.
    all_lines: u32,
    line: f32,
    /// How tall its font's capitals and figures stand, DIPs.
    cap: f32,
    bundled: Rc<BundledCheck>,
}

impl TextLayout {
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Its width (trailing spaces left out) and height (whole lines).
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn lines(&self) -> u32 {
        self.lines
    }

    pub fn line_height(&self) -> f32 {
        self.line
    }

    /// How tall its font's capitals and figures stand, DIPs.
    pub fn cap_height(&self) -> f32 {
        self.cap
    }

    /// Its first line's baseline, down from its top.
    pub fn baseline(&self) -> f32 {
        let mut lines = vec![DWRITE_LINE_METRICS::default(); self.all_lines.max(1) as usize];
        let mut n = 0;
        // SAFETY: the buffer holds as many lines as the layout has.
        let read = unsafe { self.layout.GetLineMetrics(Some(&mut lines), &mut n) };
        match read {
            Ok(()) if n > 0 => lines[0].baseline,
            _ => self.line,
        }
    }

    /// Draws it with its top-left corner at (`x`, `y`) in `color`.
    pub fn draw(&self, ctx: &ID2D1DeviceContext, x: f32, y: f32, color: Color) -> Result<()> {
        // While the contrast check reads the window, text is painted as it
        // says (see `access::contrast`).
        let Some(color) = crate::access::contrast::painted(color) else {
            return Ok(());
        };
        if crate::clip::noting() && !self.text.is_empty() {
            self.note(ctx, x, y)?;
        }
        // SAFETY: Direct2D calls on a context in BeginDraw.
        unsafe {
            let brush = ctx.CreateSolidColorBrush(&d2d(color), None)?;
            // Composition surfaces have alpha: ClearType cannot blend there.
            ctx.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            ctx.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &self.layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
            );
        }
        Ok(())
    }

    /// Says where its ink reaches, drawn at (`x`, `y`) on `ctx` (see
    /// [`crate::clip`]).
    fn note(&self, ctx: &ID2D1DeviceContext, x: f32, y: f32) -> Result<()> {
        let cut = || {
            self.all_lines > self.lines
                || self
                    .runs()
                    .is_ok_and(|runs| runs.iter().any(|r| r.ellipsis))
        };
        let mut t = Matrix3x2::default();
        // SAFETY: plain calls on a live layout and a context in BeginDraw.
        let (w, h, o) = unsafe {
            let (w, h) = (self.layout.GetMaxWidth(), self.layout.GetMaxHeight());
            // Laid out with no height to keep to, its box is read a little
            // past the lines it shows (no line is trimmed), and given back
            // its height after.
            let tall = h > 1.0e6;
            let box_h = if tall { self.size.h + 1.0 } else { h };
            if tall {
                self.layout.SetMaxHeight(box_h)?;
            }
            let read = self.layout.GetOverhangMetrics();
            if tall {
                self.layout.SetMaxHeight(h)?;
            }
            let o: DWRITE_OVERHANG_METRICS = read?;
            ctx.GetTransform(&mut t);
            (w, box_h, o)
        };
        let ink = Rect::new(
            x - o.left,
            y - o.top,
            w + o.left + o.right,
            h + o.top + o.bottom,
        );
        crate::clip::note(&self.text, cut, ink, &t);
        Ok(())
    }

    fn to16(&self, index: usize) -> u32 {
        self.shown.to16(index)
    }

    fn to_byte(&self, position: u32) -> usize {
        self.shown.to8(position)
    }

    /// The character at a point (relative to the layout's top-left).
    pub fn hit(&self, x: f32, y: f32) -> Hit {
        let (mut trailing, mut inside) = (BOOL(0), BOOL(0));
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: out-pointers to locals.
        let _ = unsafe {
            self.layout
                .HitTestPoint(x, y, &mut trailing, &mut inside, &mut m)
        };
        Hit {
            index: self.to_byte(m.textPosition),
            trailing: trailing.as_bool(),
            inside: inside.as_bool(),
        }
    }

    /// The caret before the character at `index` (after it when
    /// `trailing`): a zero-width rectangle as tall as its line.
    pub fn caret(&self, index: usize, trailing: bool) -> Rect {
        let (mut x, mut y) = (0.0, 0.0);
        let mut m = DWRITE_HIT_TEST_METRICS::default();
        // SAFETY: out-pointers to locals.
        let _ = unsafe {
            self.layout
                .HitTestTextPosition(self.to16(index), trailing, &mut x, &mut y, &mut m)
        };
        // Lines are all `line` tall, the first at the top.
        let line = ((m.top + m.height / 2.0) / self.line).floor().max(0.0);
        Rect {
            x,
            y: line * self.line,
            w: 0.0,
            h: self.line,
        }
    }

    /// Where a caret may stand: the byte offsets that start a cluster (a
    /// letter and its marks, a ligature), and the end. Arrows and Backspace
    /// move over a cluster whole.
    pub fn stops(&self) -> Vec<usize> {
        let mut count = 0;
        // SAFETY: first asks how many, then fills a buffer that size.
        let clusters = unsafe {
            match self.layout.GetClusterMetrics(None, &mut count) {
                Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
                _ => {}
            }
            let mut m = vec![DWRITE_CLUSTER_METRICS::default(); count as usize];
            if count > 0
                && self
                    .layout
                    .GetClusterMetrics(Some(&mut m), &mut count)
                    .is_err()
            {
                m.clear();
            }
            m.truncate(count as usize);
            m
        };
        let mut stops = Vec::with_capacity(clusters.len() + 1);
        let mut at = 0u32;
        for c in &clusters {
            stops.push(self.to_byte(at));
            at += u32::from(c.length);
        }
        stops.push(self.text.len());
        stops.dedup();
        stops
    }

    /// The rectangles that show `range` selected, one per piece of a line
    /// (a range crossing directions has several on one line).
    pub fn selection(&self, range: Range<usize>) -> Vec<Rect> {
        let start = self.to16(range.start);
        let length = self.to16(range.end).saturating_sub(start);
        let mut count = 0;
        // SAFETY: first asks how many, then fills a buffer that size.
        unsafe {
            match self
                .layout
                .HitTestTextRange(start, length, 0.0, 0.0, None, &mut count)
            {
                Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
                _ if count == 0 => return Vec::new(),
                _ => {}
            }
            let mut metrics = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
            if self
                .layout
                .HitTestTextRange(start, length, 0.0, 0.0, Some(&mut metrics), &mut count)
                .is_err()
            {
                return Vec::new();
            }
            metrics.truncate(count as usize);
            metrics
                .iter()
                .filter(|m| m.width > 0.0)
                .map(|m| Rect {
                    x: m.left,
                    y: m.top,
                    w: m.width,
                    h: m.height,
                })
                .collect()
        }
    }

    /// The glyph runs as drawn at (0, 0), in drawing order; the ellipsis
    /// of cut text is a run of its own.
    pub fn runs(&self) -> Result<Vec<GlyphRun>> {
        let recorder = ComObject::new(Recorder {
            raw: RefCell::default(),
            inline: Cell::new(false),
        });
        let renderer: IDWriteTextRenderer = recorder.to_interface();
        // SAFETY: draws through the recorder, which copies each run.
        unsafe { self.layout.Draw(None, &renderer, 0.0, 0.0)? };
        let raw = recorder.raw.take();
        Ok(raw
            .into_iter()
            .map(|r| GlyphRun {
                family: r.family,
                bundled: self.bundled.of(&r.face),
                size: r.size,
                level: r.level,
                glyphs: r.glyphs,
                advances: r.advances,
                x: r.x,
                y: r.y,
                text: if r.ellipsis {
                    0..0
                } else {
                    self.to_byte(r.text.start)..self.to_byte(r.text.end)
                },
                clusters: r.clusters,
                ellipsis: r.ellipsis,
                face: r.face,
            })
            .collect())
    }
}

/// A glyph run as DirectWrite handed it over (positions in UTF-16).
struct RawRun {
    family: String,
    size: f32,
    level: u32,
    glyphs: Vec<u16>,
    advances: Vec<f32>,
    x: f32,
    y: f32,
    text: Range<u32>,
    clusters: Vec<u16>,
    ellipsis: bool,
    face: IDWriteFontFace,
}

/// A text renderer that draws nothing and keeps a copy of each run.
#[implement(IDWriteTextRenderer)]
struct Recorder {
    raw: RefCell<Vec<RawRun>>,
    /// Inside an inline object (the ellipsis).
    inline: Cell<bool>,
}

impl IDWritePixelSnapping_Impl for Recorder_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const c_void) -> Result<BOOL> {
        Ok(true.into())
    }

    fn GetCurrentTransform(&self, _: *const c_void, transform: *mut DWRITE_MATRIX) -> Result<()> {
        // SAFETY: DirectWrite passes a valid out-pointer.
        unsafe {
            *transform = DWRITE_MATRIX {
                m11: 1.0,
                m12: 0.0,
                m21: 0.0,
                m22: 1.0,
                dx: 0.0,
                dy: 0.0,
            }
        };
        Ok(())
    }

    fn GetPixelsPerDip(&self, _: *const c_void) -> Result<f32> {
        Ok(1.0)
    }
}

impl IDWriteTextRenderer_Impl for Recorder_Impl {
    fn DrawGlyphRun(
        &self,
        _: *const c_void,
        x: f32,
        y: f32,
        _: DWRITE_MEASURING_MODE,
        run: *const DWRITE_GLYPH_RUN,
        description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        // SAFETY: DirectWrite passes a run and its description that are
        // valid for this call; the arrays hold `glyphCount` entries and
        // the cluster map `stringLength`.
        unsafe {
            let run = &*run;
            let n = run.glyphCount as usize;
            if n == 0 {
                // The bidi controls around numbers draw nothing.
                return Ok(());
            }
            let face = run
                .fontFace
                .as_ref()
                .ok_or_else(windows::core::Error::empty)?
                .clone();
            let family = face
                .cast::<IDWriteFontFace3>()
                .and_then(|f| f.GetFamilyNames())
                .ok()
                .and_then(|names| first_name(&names))
                .unwrap_or_default();
            let copy = |p: *const u16, n: usize| {
                if p.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(p, n).to_vec()
                }
            };
            let (text, clusters) = if description.is_null() {
                (0..0, Vec::new())
            } else {
                let d = &*description;
                (
                    d.textPosition..d.textPosition + d.stringLength,
                    copy(d.clusterMap, d.stringLength as usize),
                )
            };
            self.raw.borrow_mut().push(RawRun {
                family,
                size: run.fontEmSize,
                level: run.bidiLevel,
                glyphs: copy(run.glyphIndices, n),
                advances: if run.glyphAdvances.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(run.glyphAdvances, n).to_vec()
                },
                x,
                y,
                text,
                clusters,
                ellipsis: self.inline.get(),
                face,
            });
        }
        Ok(())
    }

    fn DrawUnderline(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_UNDERLINE,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawStrikethrough(
        &self,
        _: *const c_void,
        _: f32,
        _: f32,
        _: *const DWRITE_STRIKETHROUGH,
        _: Ref<IUnknown>,
    ) -> Result<()> {
        Ok(())
    }

    fn DrawInlineObject(
        &self,
        context: *const c_void,
        x: f32,
        y: f32,
        object: Ref<IDWriteInlineObject>,
        sideways: BOOL,
        rtl: BOOL,
        effect: Ref<IUnknown>,
    ) -> Result<()> {
        // The ellipsis of cut text: let it draw its glyphs through us.
        let Some(object) = object.as_ref() else {
            return Ok(());
        };
        let me: IDWriteTextRenderer = self.to_object().to_interface();
        self.inline.set(true);
        // SAFETY: forwards DirectWrite's own arguments.
        let drawn = unsafe {
            object.Draw(
                Some(context),
                &me,
                x,
                y,
                sideways.as_bool(),
                rtl.as_bool(),
                effect.as_ref(),
            )
        };
        self.inline.set(false);
        drawn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clock asks for another text each minute, and for none of them
    /// again: they were kept until there were 256 (4 MB in four hours).
    #[test]
    fn what_changes_with_the_time_does_not_pile_up() {
        let begun = Instant::now();
        let mut cache = Cache::new(begun);
        for minute in 0..600u32 {
            let at = begun + Duration::from_secs(60) * minute;
            assert_eq!(cache.get(&(minute, "time"), at), None);
            cache.put((minute, "time"), minute, at);
            // What is asked for each time stays.
            let same = cache.get(&(0, "name"), at);
            assert_eq!(same, (minute > 0).then_some(7), "minute {minute}");
            if same.is_none() {
                cache.put((0, "name"), 7, at);
            }
            assert!(cache.len() <= 4, "{} kept at {minute}", cache.len());
        }
    }

    #[test]
    fn a_full_generation_makes_room_for_the_next() {
        let at = Instant::now();
        let mut cache = Cache::new(at);
        for n in 0..3 * GENERATION {
            cache.put(n, n, at);
        }
        assert_eq!(cache.len(), 2 * GENERATION);
        assert_eq!(cache.get(&0, at), None);
        assert_eq!(cache.get(&(2 * GENERATION), at), Some(2 * GENERATION));
        assert_eq!(cache.get(&GENERATION, at), Some(GENERATION));
    }

    #[test]
    fn a_title_that_starts_right_to_left_is_drawn_so() {
        assert_eq!(window_title("معرض VANTA"), "\u{202b}معرض VANTA\u{202c}");
        assert_eq!(window_title("VANTA معرض"), "VANTA معرض");
        assert_eq!(window_title("VANTA Gallery"), "VANTA Gallery");
        assert_eq!(window_title("0.1.0 · معرض"), "\u{202b}0.1.0 · معرض\u{202c}");
    }

    impl Shown {
        /// The given string as it is.
        fn plain(given: &str) -> Self {
            let mut shown = Self {
                text: String::new(),
                to8: Vec::new(),
                starts: Vec::new(),
            };
            for (at, c) in given.char_indices() {
                shown.char(at, c);
            }
            shown
                .starts
                .push((given.len() as u32, shown.to8.len() as u32));
            shown.to8.push(given.len() as u32);
            shown
        }
    }

    /// Each character's place from left to right (ties: same place).
    fn places(layout: &TextLayout) -> Vec<usize> {
        let text = layout.text().to_owned();
        let xs: Vec<f32> = text
            .char_indices()
            .map(|(i, _)| layout.caret(i, false).x)
            .collect();
        let mut sorted = xs.clone();
        sorted.sort_by(f32::total_cmp);
        sorted.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        xs.iter()
            .map(|x| {
                sorted
                    .iter()
                    .position(|s| (s - x).abs() < 0.01)
                    .unwrap_or(usize::MAX)
            })
            .collect()
    }

    const MIXED: [&str; 28] = [
        "نسخة 25%",
        "25% VANTA",
        "VANTA 25%",
        "1-2",
        "(25)",
        "[نسخة 2]",
        "لا بد من VANTA (2026) [نسخة 2]",
        "قبل 5 بعد",
        "قبل 5 VANTA",
        "السعر 1,234.50 ريال",
        "#1 في القائمة",
        "-5 درجة",
        "+5",
        "2.0.1 إصدار",
        "v2.0 جديد",
        "شاشة 144Hz",
        "1080p",
        "₪5 שלום 7",
        "الساعة 10:30 صباحاً",
        "5 > 3",
        "(5) VANTA",
        "VANTA (5)",
        "25 VANTA",
        "ع1ع2",
        "قبل $5 و 7% بعد",
        "بسرعة 60fps و 120 Hz",
        "4K شاشة",
        "مثل \u{200E}#7C6CFF.",
    ];

    /// Right-to-left, where Windows with "context" digits (the default
    /// for Arabic regions) lays a number out as an Arabic one even in
    /// fullwidth digits: the places Unicode's bidi algorithm gives a
    /// European number (rules W4, W5, W7), as an English Windows shows them.
    const UNICODE: [(&str, &[usize]); 4] = [
        // "25%" stays one left-to-right number, left of VANTA.
        ("25% VANTA", &[5, 6, 7, 5, 0, 1, 2, 3, 4]),
        // "1-2" reads left to right.
        ("1-2", &[0, 1, 2]),
        // "#1" keeps # on its left.
        ("#1 في القائمة", &[9, 10, 9, 8, 8, 7, 6, 5, 4, 3, 2, 1, 0]),
        // "₪5" keeps ₪ on its left.
        ("₪5 שלום 7", &[6, 7, 6, 5, 4, 3, 2, 1, 0]),
    ];

    #[test]
    fn marked_numbers_keep_every_character_in_place_and_their_digits_latin() {
        let text = Text::new().unwrap();
        for direction in [Direction::Ltr, Direction::Rtl] {
            let para = Para::new(direction);
            for s in MIXED {
                let ours = text.layout(s, Style::BODY, para, 400.0).unwrap();
                // The same text with fullwidth digits: the same bidi class
                // as European digits, but never drawn with the region's.
                let wide: String = s
                    .chars()
                    .map(|c| {
                        if c.is_ascii_digit() {
                            char::from_u32(u32::from(c) - 0x30 + 0xFF10).unwrap()
                        } else {
                            c
                        }
                    })
                    .collect();
                let plain = text
                    .lay(&wide, Shown::plain(&wide), Style::BODY, para, 400.0)
                    .unwrap();
                let expected = match UNICODE.iter().find(|(t, _)| *t == s) {
                    Some((_, places)) if direction == Direction::Rtl => places.to_vec(),
                    _ => places(&plain),
                };
                assert_eq!(places(&ours), expected, "{direction:?} {s:?}");
                for run in ours.runs().unwrap() {
                    for &g in &run.glyphs {
                        let indic =
                            ('\u{0660}'..='\u{0669}').any(|d| g != 0 && run.glyph_for(d) == g);
                        assert!(!indic, "{direction:?} {s:?}: an Arabic-Indic digit");
                    }
                }
            }
        }
    }

    #[test]
    fn numbers_that_belong_together_read_from_the_left_in_every_direction() {
        let text = Text::new().unwrap();
        // What the line says, and the group in it.
        let lines = [
            ("1920 × 1080", "1920 × 1080"),
            ("الحجم 1920 × 1080", "1920 × 1080"),
            ("606×1080", "606×1080"),
            ("المقاس 606×1080 بكسل", "606×1080"),
            ("12 / 32 غيغابايت", "12 / 32"),
            ("استُخدم 12.4 / 31.8 غيغابايت", "12.4 / 31.8"),
            ("1–50 من 200", "1–50"),
            ("الصفحات 1–50 من 200", "1–50"),
            ("من 1-2 إلى 3", "1-2"),
            ("الرقم 050-123-4567 هنا", "050-123-4567"),
            ("الإصدار 0.3.1", "0.3.1"),
            ("البنية 26300.10253.1000", "26300.10253.1000"),
            ("الساعة 10:30:05 صباحاً", "10:30:05"),
            ("1:02 / 3:45", "1:02 / 3:45"),
            ("\u{200E}1920 × 1080\u{200E}", "1920 × 1080"),
            ("الحجم \u{200E}1920 × 1080\u{200E}، الآن", "1920 × 1080"),
            ("شاشة VANTA 1920 × 1080 جديدة", "1920 × 1080"),
        ];
        for direction in [Direction::Ltr, Direction::Rtl] {
            for digits in [Digits::Latin, Digits::ArabicIndic] {
                let para = Para::new(direction).digits(digits);
                for (line, group) in lines {
                    let laid = text.layout(line, Style::BODY, para, 600.0).unwrap();
                    let from = line.find(group).unwrap();
                    // Each character by the middle of its two edges.
                    let middles: Vec<f32> = group
                        .char_indices()
                        .map(|(i, _)| {
                            let edge = |after| laid.caret(from + i, after).x;
                            f32::midpoint(edge(false), edge(true))
                        })
                        .collect();
                    assert!(
                        middles.windows(2).all(|w| w[1] > w[0]),
                        "{direction:?} {digits:?} {line:?}: {middles:?}"
                    );
                }
            }
        }
        // Not one saying: each number keeps its own place in the line.
        for line in ["النطاق 3: 120 هرتز", "الجزء 2 - 3 دقائق", "3، 5", "1 2"]
        {
            let para = Para::new(Direction::Rtl);
            let laid = text.layout(line, Style::BODY, para, 600.0).unwrap();
            let digits: Vec<usize> = line
                .char_indices()
                .filter(|(_, c)| c.is_ascii_digit())
                .map(|(i, _)| i)
                .collect();
            let x = |i: usize| f32::midpoint(laid.caret(i, false).x, laid.caret(i, true).x);
            assert!(x(digits[0]) > x(digits[1]), "{line:?}");
        }
    }

    #[test]
    fn numbers_are_marked_only_where_windows_would_change_their_digits() {
        let marked = |s: &str, rtl| {
            Shown::new(s, Digits::Latin, rtl)
                .text
                .chars()
                .filter(|&c| is_control(c))
                .count()
                / 4
        };
        assert_eq!(marked("VANTA 7 and 8", true), 0);
        assert_eq!(marked("7 VANTA", false), 0);
        assert_eq!(marked("7 VANTA", true), 1);
        assert_eq!(marked("نسخة 2.0.1 و 3", false), 2);
        assert_eq!(marked("نسخة 25%", true), 1);
        assert_eq!(
            Shown::new("نسخة 25%", Digits::Latin, true).text,
            "نسخة \u{200F}\u{202A}25\u{202C}\u{200F}%"
        );
        assert_eq!(
            Shown::new("25% VANTA", Digits::Latin, true).text,
            "\u{200F}\u{202A}25%\u{202C}\u{200F} VANTA"
        );
        // After a left-to-right mark, as after a Latin letter for the
        // bidi algorithm: "#7C6CFF" in an Arabic sentence stays one run.
        // Windows' digits follow the Arabic letter before the mark: the
        // embedding alone keeps the 7 Latin.
        assert_eq!(
            Shown::new("مثل \u{200E}#7C6CFF.", Digits::Latin, true).text,
            "مثل \u{200E}#\u{202A}7\u{202C}C6CFF."
        );
        assert_eq!(Shown::new("قبل 5", Digits::ArabicIndic, true).text, "قبل ٥");
    }
}
