//! The Desktop page's choices (`07` P3.1), beside the ones 0.1.0 already
//! kept (`Settings::desktop_background`, `picture_dim`, `video_wallpaper_*`):
//! what the desktop shows, the slideshow, the video, blur and tint; when
//! the video pauses by itself (P3.4); how it is drawn (P3.5); the Wallpaper
//! Engine wallpapers chosen and kept (P3.2).

use serde::{Deserialize, Serialize};

use crate::desktop_background::{DesktopBackground, Fit, ScreenPicture};
use crate::ledger::{Album, Value};
use crate::settings::Settings;

/// What the desktop shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Source {
    #[default]
    Picture,
    Slideshow,
    Video,
    WallpaperEngine,
}

/// How often a slideshow moves on: Windows' own choices, milliseconds.
pub const INTERVALS: [u32; 6] = [
    60_000, 600_000, 1_800_000, 3_600_000, 21_600_000, 86_400_000,
];

/// Windows' own first interval in its Settings: 30 minutes.
const DEFAULT_INTERVAL: u32 = 1_800_000;

/// The most blur, in pixels on a picture 1920 pixels wide.
pub const MOST_BLUR: f32 = 40.0;

/// The most dim (0.1.0's).
pub const MOST_DIM: f32 = 0.8;

/// The most tint.
pub const MOST_TINT: f32 = 0.6;

/// How busy the PC may be before the video pauses, %: the least and the
/// most the slider offers, and where it starts (`07` P3.4).
pub const PAUSE_LEAST: u8 = 10;
pub const PAUSE_MOST: u8 = 90;
pub const PAUSE_AT: u8 = 40;

/// When the video pauses by itself (`07` P3.4), each a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pause {
    /// While the processor or the graphics card is busier than `above`.
    pub busy: bool,
    /// %, [`PAUSE_LEAST`] to [`PAUSE_MOST`].
    pub above: u8,
    /// While a program fills the screen.
    pub full_screen: bool,
    /// While a game is played (`01` §5's game mode).
    pub game: bool,
    /// On battery.
    pub battery: bool,
    /// While Windows is used from another PC (Remote Desktop).
    pub remote: bool,
    /// While the screens are off.
    pub screen_off: bool,
    /// While a maximised window covers its screen.
    pub covered: bool,
}

impl Default for Pause {
    fn default() -> Self {
        Self {
            busy: true,
            above: PAUSE_AT,
            full_screen: true,
            game: true,
            battery: true,
            remote: true,
            screen_off: true,
            covered: true,
        }
    }
}

impl Pause {
    /// `above` within the slider's range.
    pub fn above(&self) -> u8 {
        self.above.clamp(PAUSE_LEAST, PAUSE_MOST)
    }
}

/// The most lines a frame may be drawn with, below the file's own
/// (`07` P3.5: 1440p, 1080p, 720p).
pub const LINES: [u32; 3] = [1440, 1080, 720];

/// The most frames the player draws a second (`07` P3.5).
pub const MOST_FPS: u32 = 100;

/// How the video is drawn (`07` P3.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Quality {
    /// The most lines a frame is drawn with, one of [`LINES`]; 0 for the
    /// file's own.
    pub lines: u32,
    /// Decoded on the power-saving graphics card, when the PC has one
    /// apart from its high-performance card.
    pub integrated: bool,
    /// An HDR video in HDR on a screen in HDR mode; off maps it to SDR.
    pub hdr: bool,
}

impl Default for Quality {
    fn default() -> Self {
        Self {
            lines: 0,
            integrated: true,
            hdr: true,
        }
    }
}

impl Quality {
    /// The lines a video is drawn with at most, `short` its shorter side:
    /// `None` for its own (no cap, or one the file is not above).
    pub fn lines_for(&self, short: u32) -> Option<u32> {
        (self.lines > 0 && self.lines < short).then_some(self.lines)
    }
}

/// The resolutions a video offers below its own, `short` its shorter side.
pub fn lines_below(short: u32) -> Vec<u32> {
    LINES.into_iter().filter(|l| *l < short).collect()
}

/// The most frames drawn a second for 0.1.0's `video_wallpaper_fps_cap`
/// (0: the video's own, up to [`MOST_FPS`]).
pub fn fps_cap(cap: u32) -> u32 {
    if cap == 0 {
        MOST_FPS
    } else {
        cap.min(MOST_FPS)
    }
}

/// A graphics card's name as Windows gives it, without its trademark
/// marks: "Intel(R) UHD Graphics" is "Intel UHD Graphics".
pub fn card_name(raw: &str) -> String {
    let mut name = raw.to_owned();
    for mark in ["(R)", "(r)", "(TM)", "(tm)", "\u{ae}", "\u{2122}"] {
        name = name.replace(mark, "");
    }
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a video file is, as the page and the player read it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Facts {
    /// Its frames' size, pixels.
    pub size: (u32, u32),
    /// Frames a second (0 when the file does not say).
    pub rate: f64,
    /// HDR: PQ or HLG.
    pub hdr: bool,
}

impl Facts {
    /// The frames' shorter side: what "1080p" counts.
    pub fn short(&self) -> u32 {
        self.size.0.min(self.size.1)
    }
}

/// The page's own choices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Desktop {
    /// What the desktop shows; `None` until chosen here (then 0.1.0's
    /// choices say it: [`source`]).
    pub source: Option<Source>,
    /// The slideshow's album (a folder of pictures).
    pub album: String,
    /// How often the slideshow moves on, milliseconds (one of
    /// [`INTERVALS`]).
    pub interval: u32,
    /// The slideshow in a shuffled order.
    pub shuffle: bool,
    /// Blur, pixels on a picture 1920 wide (0 to [`MOST_BLUR`]).
    pub blur: f32,
    /// The tint's colour; none for no tint.
    pub tint: Option<[u8; 3]>,
    /// How much of the tint (0 to [`MOST_TINT`]).
    pub tint_amount: f32,
    /// The video: its file, each screen's own, its fit; kept apart from
    /// the picture's ([`video`] reads 0.1.0's choices without one).
    pub video: Option<DesktopBackground>,
    /// When the video pauses by itself; `None` until chosen here ([`pause`]
    /// reads 0.1.0's choices without it).
    pub pause: Option<Pause>,
    /// How the video is drawn.
    pub quality: Quality,
    /// The Wallpaper Engine wallpapers chosen: each one's `project.json`,
    /// the same on every screen or each screen's own (`07` P3.2).
    pub engine: Option<DesktopBackground>,
    /// The wallpapers kept in VANTA: My collection and the user's own
    /// collections.
    pub library: Library,
}

/// Wallpaper Engine wallpapers kept in VANTA, each by its id (its folder's
/// name, [`crate::wallpaper_engine::Wallpaper::id`]); Wallpaper Engine's own
/// files are never changed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Library {
    /// My collection: the wallpapers the user keeps.
    pub mine: Vec<String>,
    /// The user's own collections, in the order made; a wallpaper is in one
    /// at most.
    pub collections: Vec<Collection>,
}

/// A collection the user named.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Collection {
    pub name: String,
    /// The wallpapers in it, by id.
    pub items: Vec<String>,
}

impl Library {
    /// Whether `id` is in My collection.
    pub fn keeps(&self, id: &str) -> bool {
        self.mine.iter().any(|m| m == id)
    }

    /// Puts `id` in My collection or takes it out.
    pub fn keep(&mut self, id: &str, on: bool) {
        self.mine.retain(|m| m != id);
        if on {
            self.mine.push(id.to_owned());
        }
    }

    /// The collection `id` is in.
    pub fn collection_of(&self, id: &str) -> Option<usize> {
        self.collections
            .iter()
            .position(|c| c.items.iter().any(|i| i == id))
    }

    /// Puts `id` in collection `to` (`None`: in none), out of any other.
    pub fn put(&mut self, id: &str, to: Option<usize>) {
        for c in &mut self.collections {
            c.items.retain(|i| i != id);
        }
        if let Some(c) = to.and_then(|i| self.collections.get_mut(i)) {
            c.items.push(id.to_owned());
        }
    }

    /// Makes a collection named `name` (trimmed) and gives its place; one of
    /// that name already there is given instead; `None` for no name.
    pub fn make(&mut self, name: &str) -> Option<usize> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if let Some(i) = self
            .collections
            .iter()
            .position(|c| c.name.to_lowercase() == name.to_lowercase())
        {
            return Some(i);
        }
        self.collections.push(Collection {
            name: name.to_owned(),
            items: Vec::new(),
        });
        Some(self.collections.len() - 1)
    }
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            source: None,
            album: String::new(),
            interval: DEFAULT_INTERVAL,
            shuffle: false,
            blur: 0.0,
            tint: None,
            tint_amount: 0.3,
            video: None,
            pause: None,
            quality: Quality::default(),
            engine: None,
            library: Library::default(),
        }
    }
}

/// When the video pauses by itself: the page's choices, or 0.1.0's (a
/// program filling the screen, a maximised window over it, battery) with
/// the rest on.
pub fn pause(s: &Settings) -> Pause {
    s.desktop.pause.unwrap_or(Pause {
        full_screen: s.video_wallpaper_pause_fullscreen,
        covered: s.video_wallpaper_pause_covered,
        battery: s.video_wallpaper_pause_battery,
        ..Pause::default()
    })
}

/// What the desktop shows as the settings have it: the page's choice, or
/// what 0.1.0's choices made it (a video, a picture), or nothing of
/// VANTA's (`None`: Windows' own background).
///
/// A fit kept without a picture (a slideshow's) makes no picture the
/// source.
pub fn source(s: &Settings) -> Option<Source> {
    s.desktop.source.or_else(|| {
        let bg = s.desktop_background.as_ref();
        if s.video_wallpaper_enabled
            || bg.is_some_and(|b| b.paths().any(crate::desktop_background::is_video))
        {
            Some(Source::Video)
        } else {
            picture_chosen(s).then_some(Source::Picture)
        }
    })
}

/// Whether a picture is chosen here (`desktop_background` alone may hold
/// only a fit).
pub fn picture_chosen(s: &Settings) -> bool {
    s.desktop_background
        .as_ref()
        .is_some_and(|b| b.paths().next().is_some())
}

/// The fits a video offers: a picture's but Tile and Custom.
pub fn video_fit(fit: Fit) -> Fit {
    match fit {
        Fit::Tile | Fit::Custom => Fit::Fill,
        f => f,
    }
}

/// The video chosen: the page's, or what 0.1.0's choices made it (a video
/// among `desktop_background`'s files, or `video_wallpaper_*`); none
/// without a file.
pub fn video(s: &Settings) -> Option<DesktopBackground> {
    use crate::desktop_background::is_video;
    if let Some(v) = &s.desktop.video {
        return v.paths().next().is_some().then(|| DesktopBackground {
            fit: video_fit(v.fit),
            ..v.clone()
        });
    }
    if let Some(bg) = &s.desktop_background {
        let screens: Vec<ScreenPicture> = bg
            .screens
            .iter()
            .filter(|p| is_video(&p.path))
            .cloned()
            .collect();
        let path = if is_video(&bg.path) && screens.len() == bg.screens.len() {
            bg.path.clone()
        } else {
            String::new()
        };
        if !path.is_empty() || !screens.is_empty() {
            return Some(DesktopBackground {
                path,
                fit: video_fit(bg.fit),
                screens,
                view: None,
                views: Vec::new(),
            });
        }
    }
    (s.video_wallpaper_enabled && !s.video_wallpaper_path.is_empty()).then(|| DesktopBackground {
        path: s.video_wallpaper_path.clone(),
        fit: match s.video_wallpaper_fit.as_str() {
            "fit" => Fit::Fit,
            "stretch" => Fit::Stretch,
            "center" => Fit::Center,
            _ => Fit::Fill,
        },
        screens: Vec::new(),
        view: None,
        views: Vec::new(),
    })
}

/// The players to run while the desktop shows the video, on the attached
/// `screens` (Windows' ids): `(screen, file)`, `None` for one player on
/// every screen (the same video, or one across them all): one decode
/// whenever every screen shows the same file.
///
/// A Wallpaper Engine video wallpaper plays here too, from its own file
/// (`07` P3.3): [`engine_video`].
pub fn players(s: &Settings, screens: &[String]) -> Vec<(Option<String>, String)> {
    if source(s) == Some(Source::WallpaperEngine) {
        let each: Vec<(Option<String>, String)> = engine_choice(s, screens)
            .into_iter()
            .filter_map(|(id, file)| Some((id, engine_video(&file)?)))
            .collect();
        return one_if_same(each, screens);
    }
    if source(s) != Some(Source::Video) {
        return Vec::new();
    }
    let Some(v) = video(s) else {
        return Vec::new();
    };
    if v.screens.is_empty() || v.fit == Fit::Span {
        let path = v.paths().next().unwrap_or_default().to_owned();
        return vec![(None, path)];
    }
    one_if_same(each_screen(&v, screens), screens)
}

/// Each screen's file of `bg`: `(screen, file)` for the attached `screens`
/// (or, with none given, those it names).
fn each_screen(bg: &DesktopBackground, screens: &[String]) -> Vec<(Option<String>, String)> {
    let ids: Vec<String> = if screens.is_empty() {
        bg.screens.iter().map(|p| p.screen.clone()).collect()
    } else {
        screens.to_vec()
    };
    ids.into_iter()
        .map(|id| {
            let path = bg.path_for(&id).to_owned();
            (Some(id), path)
        })
        .filter(|(_, p)| !p.is_empty())
        .collect()
}

/// One for every screen (`None`) when each of the `screens` has the same.
fn one_if_same(
    each: Vec<(Option<String>, String)>,
    screens: &[String],
) -> Vec<(Option<String>, String)> {
    let same = !screens.is_empty()
        && each.len() == screens.len()
        && each.windows(2).all(|w| w[0].1 == w[1].1);
    match each.first() {
        Some((_, path)) if same => vec![(None, path.clone())],
        _ => each,
    }
}

/// The Wallpaper Engine wallpaper chosen for each screen (`07` P3.2):
/// `(screen, project.json)`, `None` = every screen; nothing unless it is
/// the source.
pub fn engine_choice(s: &Settings, screens: &[String]) -> Vec<(Option<String>, String)> {
    if source(s) != Some(Source::WallpaperEngine) {
        return Vec::new();
    }
    let Some(e) = s.desktop.engine.as_ref() else {
        return Vec::new();
    };
    if e.screens.is_empty() {
        return if e.path.is_empty() {
            Vec::new()
        } else {
            vec![(None, e.path.clone())]
        };
    }
    each_screen(e, screens)
}

/// The wallpaper whose `project.json` is `file`, read from its folder.
pub fn engine_wallpaper(file: &str) -> Option<crate::wallpaper_engine::Wallpaper> {
    let path = std::path::Path::new(file);
    let json = std::fs::read_to_string(path).ok()?;
    crate::wallpaper_engine::parse_project(path.parent()?, &json)
}

/// The video VANTA plays for the Wallpaper Engine wallpaper `file`: a
/// video one's own file, when it is there (`07` P3.3: no Wallpaper Engine
/// needed).
pub fn engine_video(file: &str) -> Option<String> {
    engine_wallpaper(file)
        .filter(|w| w.kind == "video")
        .and_then(|w| w.media)
}

/// A file for each screen: `(screen, file)`, `None` for every screen.
pub type OnScreens = Vec<(Option<String>, String)>;

/// What Wallpaper Engine itself is to show for the settings `s` on the
/// attached `screens`: its scene, web and application wallpapers
/// (`(screen, project.json)`), and the screens where VANTA plays one of its
/// video wallpapers (Wallpaper Engine's own closed there).
pub fn engine_asks(s: &Settings, screens: &[String]) -> (OnScreens, Vec<Option<String>>) {
    let mut shows = Vec::new();
    let mut played = Vec::new();
    for (screen, file) in engine_choice(s, screens) {
        if engine_video(&file).is_some() {
            played.push(screen);
        } else {
            shows.push((screen, file));
        }
    }
    (shows, played)
}

/// How the player shows its video: the video's fit and the adjustments;
/// a Wallpaper Engine video fills its screen as it is (the page offers
/// neither for it).
pub fn player_look(s: &Settings) -> (Fit, Adjust) {
    if source(s) == Some(Source::WallpaperEngine) {
        return (Fit::Fill, Adjust::default());
    }
    (video(s).map_or(Fit::Fill, |v| v.fit), Adjust::of(s))
}

/// The adjustments on what the desktop shows.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Adjust {
    /// 0 to [`MOST_DIM`].
    pub dim: f32,
    /// Pixels on a picture 1920 wide.
    pub blur: f32,
    /// The colour and how much of it.
    pub tint: Option<([u8; 3], f32)>,
}

impl Adjust {
    /// The adjustments the settings ask for, each within its range.
    pub fn of(s: &Settings) -> Self {
        let d = &s.desktop;
        Self {
            dim: (s.picture_dim as f32).clamp(0.0, MOST_DIM),
            blur: d.blur.clamp(0.0, MOST_BLUR),
            tint: d
                .tint
                .map(|c| (c, d.tint_amount.clamp(0.0, MOST_TINT)))
                .filter(|(_, a)| *a > 0.0),
        }
    }

    /// Whether the picture shows as it is.
    pub fn none(&self) -> bool {
        self.dim <= 0.0 && self.blur <= 0.0 && self.tint.is_none()
    }
}

/// What Windows is to show for a picture background `bg` on the attached
/// `screens` (Windows' ids), each screen's file given by `file` (the
/// picture, or VANTA's adjusted copy of it for that screen).
pub fn pictures(
    bg: &DesktopBackground,
    screens: &[String],
    mut file: impl FnMut(&str, &str) -> String,
) -> Value {
    Value::Desktop {
        pictures: screens
            .iter()
            .map(|id| (id.clone(), file(id, bg.path_for(id))))
            .collect(),
        fit: bg.fit.position(),
        slideshow: None,
        spotlight: false,
    }
}

/// What Windows is to show for the slideshow in `d`, fitted as `fit`.
pub fn slideshow(d: &Desktop, fit: Fit) -> Value {
    Value::Desktop {
        pictures: Vec::new(),
        fit: fit.position(),
        slideshow: Some(Album {
            folder: d.album.clone(),
            tick: if INTERVALS.contains(&d.interval) {
                d.interval
            } else {
                DEFAULT_INTERVAL
            },
            shuffle: d.shuffle,
        }),
        spotlight: false,
    }
}

/// The picture Windows shows (`now`) as a choice of VANTA's, each screen's
/// own where they differ: what a row changes before a picture is chosen
/// here. None for a plain colour, a slideshow and Windows Spotlight, whose
/// pictures change by themselves.
pub fn shown_picture(now: &Value) -> Option<DesktopBackground> {
    let Value::Desktop {
        pictures,
        fit,
        slideshow: None,
        spotlight: false,
    } = now
    else {
        return None;
    };
    let (_, first) = pictures.first()?;
    if pictures.iter().any(|(_, path)| path.is_empty()) {
        return None;
    }
    let screens = if pictures.iter().all(|(_, path)| path == first) {
        Vec::new()
    } else {
        pictures
            .iter()
            .map(|(screen, path)| ScreenPicture {
                screen: screen.clone(),
                path: path.clone(),
            })
            .collect()
    };
    Some(DesktopBackground {
        path: first.clone(),
        fit: Fit::from_position(*fit),
        screens,
        view: None,
        views: Vec::new(),
    })
}

/// What Windows showed before VANTA as 0.1.0 kept it
/// (`desktop_background_before`), on the attached `screens`.
pub fn kept_by_old(bg: &DesktopBackground, screens: &[String]) -> Value {
    pictures(bg, screens, |_, path| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quality_offers_only_what_the_file_has() {
        let s = Settings::default();
        assert_eq!(s.desktop.quality, Quality::default());
        assert!(s.desktop.quality.integrated && s.desktop.quality.hdr);
        // A 4K video offers every cap, a 1080p one only 720p, a 720p one
        // none.
        assert_eq!(lines_below(2160), vec![1440, 1080, 720]);
        assert_eq!(lines_below(1080), vec![720]);
        assert!(lines_below(720).is_empty());
        let capped = Quality {
            lines: 1080,
            ..Quality::default()
        };
        assert_eq!(capped.lines_for(2160), Some(1080));
        // The file is not above the cap: drawn as it is.
        assert_eq!(capped.lines_for(1080), None);
        assert_eq!(capped.lines_for(720), None);
        assert_eq!(Quality::default().lines_for(2160), None);
        // A portrait video counts its shorter side.
        let portrait = Facts {
            size: (2160, 3840),
            ..Facts::default()
        };
        assert_eq!(portrait.short(), 2160);
        // The video's own rate draws at most 100 a second.
        assert_eq!(fps_cap(0), MOST_FPS);
        assert_eq!(fps_cap(24), 24);
        assert_eq!(fps_cap(144), MOST_FPS);
        // My collection and the user's collections, by id.
        let mut library = Library::default();
        library.keep("100", true);
        library.keep("100", true);
        assert_eq!(library.mine, ["100"]);
        assert!(library.keeps("100"));
        let night = library.make(" Night ").unwrap();
        assert_eq!(library.make("night"), Some(night), "one of that name");
        assert_eq!(library.make("  "), None);
        let sea = library.make("Sea").unwrap();
        library.put("100", Some(night));
        library.put("100", Some(sea));
        assert_eq!(library.collection_of("100"), Some(sea), "in one at most");
        assert!(library.collections[night].items.is_empty());
        library.put("100", None);
        assert_eq!(library.collection_of("100"), None);
        library.keep("100", false);
        assert!(!library.keeps("100"));
        let json = serde_json::to_string(&Desktop::default()).unwrap();
        assert!(json.contains("\"library\":{\"mine\":[]"), "{json}");
        // The power-saving card is named plainly.
        assert_eq!(card_name("Intel(R) UHD Graphics"), "Intel UHD Graphics");
        assert_eq!(card_name("AMD Radeon(TM) Graphics"), "AMD Radeon Graphics");
        assert_eq!(card_name("NVIDIA GeForce MX250"), "NVIDIA GeForce MX250");
        let json = serde_json::to_string(&Desktop::default()).unwrap();
        assert!(json.contains("\"quality\":{\"lines\":0"), "{json}");
        let back: Desktop = serde_json::from_str(r#"{"quality":{"lines":720}}"#).unwrap();
        assert_eq!(back.quality.lines, 720);
        assert!(back.quality.integrated, "missing fields are their defaults");
    }

    #[test]
    fn the_pause_is_the_pages_or_what_old_choices_made_it() {
        let mut s = Settings::default();
        // Every switch on at first, at 40 %.
        assert_eq!(pause(&s), Pause::default());
        assert_eq!(pause(&s).above(), 40);
        // 0.1.0's three switches are read until the page chooses.
        s.video_wallpaper_pause_battery = false;
        s.video_wallpaper_pause_covered = false;
        let old = pause(&s);
        assert!(!old.battery && !old.covered && old.full_screen && old.busy);
        let mine = Pause {
            above: 95,
            remote: false,
            ..Pause::default()
        };
        s.desktop.pause = Some(mine);
        assert_eq!(pause(&s), mine);
        // Out of the slider's range, it is taken to its end.
        assert_eq!(pause(&s).above(), PAUSE_MOST);
        let json = serde_json::to_string(&s.desktop).unwrap();
        assert!(json.contains("\"screenOff\":true"), "{json}");
        let back: Desktop = serde_json::from_str(&json).unwrap();
        assert_eq!(back.pause, Some(mine));
    }

    #[test]
    fn the_source_is_the_pages_or_what_old_choices_made_it() {
        let mut s = Settings::default();
        assert_eq!(source(&s), None);
        s.desktop_background = Some(DesktopBackground {
            path: r"C:\p\sea.jpg".into(),
            fit: Fit::Fill,
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        });
        assert_eq!(source(&s), Some(Source::Picture));
        s.video_wallpaper_enabled = true;
        assert_eq!(source(&s), Some(Source::Video));
        s.desktop.source = Some(Source::Slideshow);
        assert_eq!(source(&s), Some(Source::Slideshow));
    }

    /// The slideshow's fit is kept where the picture's is: alone, it does
    /// not turn the page to Picture.
    #[test]
    fn a_fit_without_a_picture_is_no_picture_chosen() {
        let mut only_fit = picture("");
        only_fit.fit = Fit::Stretch;
        let mut s = Settings::default();
        s.desktop_background = Some(only_fit);
        assert!(!picture_chosen(&s));
        assert_eq!(source(&s), None);
        s.desktop_background = Some(picture("a.jpg"));
        assert!(picture_chosen(&s));
        assert_eq!(source(&s), Some(Source::Picture));
    }

    #[test]
    fn the_picture_windows_shows_is_taken_as_it_lies() {
        let shows = |files: &[(&str, &str)], spotlight: bool| Value::Desktop {
            pictures: files
                .iter()
                .map(|(id, file)| ((*id).to_owned(), (*file).to_owned()))
                .collect(),
            fit: Fit::Stretch.position(),
            slideshow: None,
            spotlight,
        };
        let same = shown_picture(&shows(&[("one", "a.jpg"), ("two", "a.jpg")], false)).unwrap();
        assert_eq!((same.path.as_str(), same.fit), ("a.jpg", Fit::Stretch));
        assert!(same.screens.is_empty());
        // Each screen keeps its own.
        let own = shown_picture(&shows(&[("one", "a.jpg"), ("two", "b.jpg")], false)).unwrap();
        assert_eq!(own.path_for("one"), "a.jpg");
        assert_eq!(own.path_for("two"), "b.jpg");
        // A plain colour, no screen, Spotlight, a slideshow: none.
        assert_eq!(shown_picture(&shows(&[("one", "")], false)), None);
        assert_eq!(shown_picture(&shows(&[], false)), None);
        assert_eq!(shown_picture(&shows(&[("one", "a.jpg")], true)), None);
        let album = slideshow(&Desktop::default(), Fit::Fill);
        assert_eq!(shown_picture(&album), None);
    }

    #[test]
    fn each_screen_gets_its_file_and_the_fit_is_windows_position() {
        let bg = DesktopBackground {
            path: "a.jpg".into(),
            fit: Fit::Span,
            screens: vec![ScreenPicture {
                screen: "two".into(),
                path: "b.jpg".into(),
            }],
            view: None,
            views: Vec::new(),
        };
        let screens = ["one".to_owned(), "two".to_owned()];
        let v = pictures(&bg, &screens, |id, p| format!("{id}:{p}"));
        assert_eq!(
            v,
            Value::Desktop {
                pictures: vec![
                    ("one".into(), "one:a.jpg".into()),
                    ("two".into(), "two:b.jpg".into()),
                ],
                fit: 5,
                slideshow: None,
                spotlight: false,
            }
        );
    }

    #[test]
    fn a_slideshow_keeps_to_windows_intervals() {
        let mut d = Desktop {
            album: r"C:\p".into(),
            interval: 1234,
            shuffle: true,
            ..Desktop::default()
        };
        let Value::Desktop {
            slideshow: Some(a),
            pictures,
            fit,
            ..
        } = slideshow(&d, Fit::Fit)
        else {
            panic!("no slideshow");
        };
        assert!(pictures.is_empty());
        assert_eq!((a.tick, a.shuffle, fit), (DEFAULT_INTERVAL, true, 3));
        d.interval = INTERVALS[0];
        let Value::Desktop {
            slideshow: Some(a), ..
        } = slideshow(&d, Fit::Fit)
        else {
            panic!("no slideshow");
        };
        assert_eq!(a.tick, 60_000);
    }

    fn picture(path: &str) -> DesktopBackground {
        DesktopBackground {
            path: path.into(),
            fit: Fit::Fill,
            screens: Vec::new(),
            view: None,
            views: Vec::new(),
        }
    }

    #[test]
    fn the_video_is_the_pages_or_what_old_choices_made_it() {
        let mut s = Settings::default();
        assert_eq!(video(&s), None);
        // 0.1.0's Background page.
        s.video_wallpaper_enabled = true;
        s.video_wallpaper_path = r"C:\v\sea.mp4".into();
        s.video_wallpaper_fit = "stretch".into();
        let v = video(&s).unwrap();
        assert_eq!((v.path.as_str(), v.fit), (r"C:\v\sea.mp4", Fit::Stretch));
        // 0.1.0's profile background: a video on one screen, a picture on
        // the other; the picture is Windows'.
        let mut bg = picture("a.jpg");
        bg.screens = vec![
            ScreenPicture {
                screen: "one".into(),
                path: "a.jpg".into(),
            },
            ScreenPicture {
                screen: "two".into(),
                path: "b.mp4".into(),
            },
        ];
        bg.fit = Fit::Custom;
        s.desktop_background = Some(bg);
        let v = video(&s).unwrap();
        assert_eq!(v.path, "");
        assert_eq!(v.screens.len(), 1);
        assert_eq!((v.path_for("two"), v.fit), ("b.mp4", Fit::Fill));
        // The page's own wins, without Tile.
        let mut own = picture("c.mp4");
        own.fit = Fit::Tile;
        s.desktop.video = Some(own);
        let v = video(&s).unwrap();
        assert_eq!((v.path.as_str(), v.fit), ("c.mp4", Fit::Fill));
    }

    #[test]
    fn a_player_runs_for_every_screen_or_each_its_own_while_the_video_shows() {
        let mut s = Settings::default();
        let ids = ["one".to_owned(), "two".to_owned()];
        s.desktop.video = Some(picture("a.mp4"));
        // Not the source: nothing plays.
        assert!(players(&s, &ids).is_empty());
        s.desktop.source = Some(Source::Video);
        assert_eq!(players(&s, &ids), vec![(None, "a.mp4".to_owned())]);
        let mut each = picture("a.mp4");
        each.screens = vec![ScreenPicture {
            screen: "two".into(),
            path: "b.mp4".into(),
        }];
        s.desktop.video = Some(each.clone());
        assert_eq!(
            players(&s, &ids),
            vec![
                (Some("one".to_owned()), "a.mp4".to_owned()),
                (Some("two".to_owned()), "b.mp4".to_owned()),
            ]
        );
        // The same file on both: one player, one decode.
        let mut twice = each.clone();
        twice.screens.push(ScreenPicture {
            screen: "one".into(),
            path: "b.mp4".into(),
        });
        s.desktop.video = Some(twice);
        assert_eq!(players(&s, &ids), vec![(None, "b.mp4".to_owned())]);
        // Across all screens: one player.
        each.fit = Fit::Span;
        s.desktop.video = Some(each);
        assert_eq!(players(&s, &ids), vec![(None, "a.mp4".to_owned())]);
        // No file: nothing.
        s.desktop.video = Some(picture(""));
        assert!(players(&s, &ids).is_empty());
    }

    #[test]
    fn a_wallpaper_engine_video_plays_here_and_the_rest_go_to_it() {
        let dir = std::env::temp_dir().join(format!("vanta-engine-asks-{}", std::process::id()));
        let item = |id: &str, json: &str| {
            let d = dir.join(id);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("project.json"), json).unwrap();
            d
        };
        let sea = item("1", r#"{"title":"Sea","type":"video","file":"sea.mp4"}"#);
        std::fs::write(sea.join("sea.mp4"), b"video").unwrap();
        let sea = sea.join("project.json").display().to_string();
        let city = item("2", r#"{"title":"City","type":"scene","file":"scene.pkg"}"#)
            .join("project.json")
            .display()
            .to_string();
        let gone = item("3", r#"{"title":"Gone","type":"video","file":"gone.mp4"}"#)
            .join("project.json")
            .display()
            .to_string();
        let mut s = Settings::default();
        let ids = ["one".to_owned(), "two".to_owned()];
        s.desktop.engine = Some(picture(&sea));
        // Not the source: nothing.
        assert!(players(&s, &ids).is_empty());
        assert_eq!(engine_asks(&s, &ids), (Vec::new(), Vec::new()));
        s.desktop.source = Some(Source::WallpaperEngine);
        let video = dir.join("1").join("sea.mp4").display().to_string();
        assert_eq!(players(&s, &ids), vec![(None, video.clone())]);
        assert_eq!(engine_asks(&s, &ids), (Vec::new(), vec![None]));
        // One each: the video here on one, the scene in Wallpaper Engine.
        let mut each = picture(&sea);
        each.screens = vec![ScreenPicture {
            screen: "two".into(),
            path: city.clone(),
        }];
        s.desktop.engine = Some(each);
        assert_eq!(players(&s, &ids), vec![(Some("one".to_owned()), video)]);
        assert_eq!(
            engine_asks(&s, &ids),
            (
                vec![(Some("two".to_owned()), city)],
                vec![Some("one".to_owned())]
            )
        );
        // A video whose file is gone is not played here.
        s.desktop.engine = Some(picture(&gone));
        assert!(players(&s, &ids).is_empty());
        // It fills the screen, unadjusted; the video's own fit and the
        // adjustments are the Video source's.
        s.picture_dim = 40.0;
        let mut v = picture("a.mp4");
        v.fit = Fit::Fit;
        s.desktop.video = Some(v);
        assert_eq!(player_look(&s), (Fit::Fill, Adjust::default()));
        s.desktop.source = Some(Source::Video);
        assert_eq!(player_look(&s), (Fit::Fit, Adjust::of(&s)));
        assert!(!Adjust::of(&s).none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_adjustments_stay_in_their_ranges() {
        let mut s = Settings::default();
        assert!(Adjust::of(&s).none());
        s.picture_dim = 2.0;
        s.desktop.blur = 99.0;
        s.desktop.tint = Some([1, 2, 3]);
        s.desktop.tint_amount = 5.0;
        let a = Adjust::of(&s);
        assert_eq!(
            (a.dim, a.blur, a.tint),
            (MOST_DIM, MOST_BLUR, Some(([1, 2, 3], MOST_TINT)))
        );
        s.desktop.tint_amount = 0.0;
        assert_eq!(Adjust::of(&s).tint, None);
    }
}
