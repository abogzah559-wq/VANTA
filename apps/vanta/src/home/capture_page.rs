//! The Capture page (`05` C8), in seven groups: what is captured
//! ([`super::capture_sources`]); how good the videos are (C2); what they
//! sound like ([`super::capture_sound`], C3); what the instant replay keeps
//! ([`super::capture_replay`], C5); where all of it goes
//! ([`super::capture_files`], C4, and [`super::capture_shots`], C6); what
//! else happens while a recording runs ([`super::capture_control`]) and is
//! drawn over it ([`super::capture_over`], C6); and, for those who know,
//! how the encoder works, with a recording to try it
//! ([`super::capture_test`], C8).
//!
//! The presets as cards, each with what it comes to on this PC; then the
//! options one by one under what a minute of them takes. The options show
//! what the preset chosen means; changing one makes the choice "Custom",
//! from there. Whether HDR is recorded is no part of a preset.
//!
//! What this PC can do is asked on a thread ([`super::capture_video`]): the
//! codecs listed are the graphics card's, and without any the page says
//! that the processor does the work, and how much of it. The page is made
//! again when the answer comes.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_capture::codec::{
    megabytes_a_minute, Able, Codec, Preset, Rate, Video, BEST, FPS, HEIGHTS, LEAST, RATES,
    SOFTWARE,
};
use vanta_core::files::Part;
use vanta_core::settings::Settings;
use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Size, Stack, Track};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{SettingGroup, SettingRow, Tile, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::pick::Segmented;
use vanta_ui::widgets::range::{Slider, Stepper};
use vanta_ui::widgets::select::Select;
use vanta_ui::widgets::status::{Banner, Tone};
use vanta_ui::widgets::{Context, Range, Widget};
use windows::core::Result;

use super::capture_control;
use super::capture_files;
use super::capture_inside;
use super::capture_over;
use super::capture_replay;
use super::capture_shots;
use super::capture_sound;
use super::capture_sources;
use super::capture_test;
use super::capture_video::{self, of_preset, preset, wanted, Pc};
use super::options::Index;
use super::page::{columns, over_all, Frame};
use super::pages;
use super::parts;
use super::settings::{Content, Making, Spot};
use crate::i18n::{arabic, tr, trf, trn};
use crate::recorder::State;
use crate::recorder_host;

/// The page's title, as the settings window's index has it.
pub const PAGE: &str = "Capture";

/// The presets' names and what each is for.
pub(super) const PRESETS: [(Preset, &str, &str); 4] = [
    (
        Preset::Performance,
        "Performance",
        "The least work for the graphics card.",
    ),
    (
        Preset::Balanced,
        "Balanced",
        "Sharp videos of a sensible size.",
    ),
    (
        Preset::Quality,
        "Quality",
        "As close to the screen as it gets, in larger files.",
    ),
    (Preset::Custom, "Custom", "The options below, your way."),
];

/// How the encoder keeps to a size.
const KINDS: [(&str, &str); 3] = [
    (
        "Constant quality",
        "Every scene looks as good; busy ones take more room.",
    ),
    (
        "Constant bitrate",
        "Every second takes the same room, whatever it shows.",
    ),
    (
        "Variable bitrate",
        "About this much a second, and more in busy scenes.",
    ),
];

/// The qualities with a name, from the least: the constant quality each
/// is, and how it looks.
const LEVELS: [(u8, &str, &str); 4] = [
    (32, "Low", "Small files; fast scenes blur a little."),
    (24, "Good", "Clean, even when much moves."),
    (19, "High", "Hard to tell from the game itself."),
    (12, "Highest", "Nearly lossless, for editing."),
];

/// The bitrates the slider goes over, megabits a second.
const BITRATES: (f64, f64, f64) = (5.0, 150.0, 5.0);

/// The longest between key frames, seconds.
const KEY_MOST: f64 = 10.0;

const CAPTION_FASTER: &str =
    "Your screen shows {} a second: recording more only makes larger files.";

/// Which way of [`KINDS`] a rate is.
fn kind_of(rate: Rate) -> usize {
    match rate {
        Rate::Quality(_) => 0,
        Rate::Constant(_) => 1,
        Rate::Variable(_) => 2,
    }
}

/// The level nearest to the constant quality `q`.
fn level_of(q: u8) -> usize {
    let far = |i: &usize| LEVELS[*i].0.abs_diff(q);
    (0..LEVELS.len()).min_by_key(far).unwrap_or(1)
}

/// Where the one of `all` nearest to `n` is; the last (0: the screen's
/// own) only for itself.
fn nearest(all: &[u32], n: u32) -> usize {
    if let Some(i) = all.iter().position(|v| *v == n) {
        return i;
    }
    let near = all.iter().enumerate().filter(|(_, v)| **v != 0);
    near.min_by_key(|(_, v)| v.abs_diff(n))
        .map_or(0, |(i, _)| i)
}

/// A codec's name, the same in every language, and what it is like.
pub(super) fn codec_words(c: Codec) -> (&'static str, &'static str) {
    match c {
        Codec::H264 => ("H.264", "Plays everywhere."),
        Codec::Hevc => (
            "HEVC",
            "Smaller files than H.264; some old players can't open them.",
        ),
        Codec::Av1 => ("AV1", "The smallest files; only recent players open them."),
    }
}

/// The room `mb` megabytes take, about, in words.
fn room(mb: u32) -> String {
    if mb >= 1000 {
        trf("≈ {} GB", &[&format!("{:.1}", f64::from(mb) / 1000.0)])
    } else {
        // No more figures than a guess has.
        let step = if mb >= 100 { 10 } else { 5 };
        trf("≈ {} MB", &[&((mb + step / 2) / step * step)])
    }
}

/// A video's size in words.
fn pixels((w, h): (u32, u32)) -> String {
    super::capture_part::size_text(w as i32, h as i32)
}

/// A minute of `v` on `pc`, megabytes.
pub(super) fn minute(pc: &Pc, v: &Video, s: &Settings) -> u32 {
    megabytes_a_minute(pc.about(v), capture_sound::tracks(s))
}

fn log(e: &dyn std::fmt::Display) {
    crate::log::error("capture page", e);
}

/// The page's controls, set again from the settings after each change.
struct Controls {
    cx: Rc<Context>,
    /// What the page was made for; none while it is asked.
    pc: Option<Pc>,
    /// The codecs in the list.
    codecs: Vec<Codec>,
    cards: Vec<(Preset, Tile, [Value; 2])>,
    plain: Plain,
    advanced: Advanced,
}

/// What the page says at its top while the recorder has something that a
/// change of the settings leaves as it is, or ends.
struct Running {
    cx: Rc<Context>,
    column: NodeId,
    /// Their place in the column.
    at: usize,
    /// While a recording runs, and while the replay keeps something.
    banners: [Banner; 2],
}

/// Which of [`Running`]'s is said.
fn said_while(state: State) -> Option<usize> {
    match state {
        State::Recording | State::Held => Some(0),
        State::Keeping | State::Paused => Some(1),
        State::Off | State::Waiting | State::Starting | State::Failed => None,
    }
}

impl Running {
    fn show(&self) {
        let said = said_while(recorder_host::status().state);
        let (column, at) = (self.column, self.at);
        let nodes = self.banners.each_ref().map(Widget::node);
        self.cx.change_tree(move |tree| {
            for (i, node) in nodes.into_iter().enumerate() {
                let shown = tree.parent(node).is_some();
                if said != Some(i) && shown {
                    tree.detach(node);
                } else if said == Some(i) && !shown {
                    tree.insert(column, at, node);
                }
            }
        });
    }
}

/// The options everybody has an opinion on.
struct Plain {
    group: SettingGroup,
    minute: (SettingRow, Value),
    size: (SettingRow, Segmented),
    fps: (SettingRow, Segmented),
    level: (SettingRow, Segmented),
    hdr: (SettingRow, Toggle),
}

/// The rest of them.
struct Advanced {
    group: SettingGroup,
    codec: (SettingRow, Select),
    kind: (SettingRow, Select),
    quality: (SettingRow, Slider),
    bitrate: (SettingRow, Slider),
    key: (SettingRow, Stepper),
}

thread_local! {
    /// The page's controls while it is built (its view keeps them).
    static SHOWN: RefCell<Weak<Controls>> = RefCell::default();
    static RUNNING: RefCell<Weak<Running>> = RefCell::default();
    static SOURCES: RefCell<Weak<capture_sources::Controls>> = RefCell::default();
    static SOUND: RefCell<Weak<capture_sound::Controls>> = RefCell::default();
    static REPLAY: RefCell<Weak<capture_replay::Controls>> = RefCell::default();
    static FILES: RefCell<Weak<capture_files::Controls>> = RefCell::default();
    static CONTROL: RefCell<Weak<capture_control::Controls>> = RefCell::default();
    static OVER: RefCell<Weak<capture_over::Controls>> = RefCell::default();
    static SHOTS: RefCell<Weak<capture_shots::Controls>> = RefCell::default();
}

fn shown() -> Option<Rc<Controls>> {
    SHOWN.with(|s| s.borrow().upgrade())
}

/// The page's choice of what is captured, while it is there.
pub(super) fn sources() -> Option<Rc<capture_sources::Controls>> {
    SOURCES.with(|s| s.borrow().upgrade())
}

/// The page's sound settings, while it is there.
pub(super) fn sound() -> Option<Rc<capture_sound::Controls>> {
    SOUND.with(|s| s.borrow().upgrade())
}

/// The page's settings of files, while it is there.
pub(super) fn files() -> Option<Rc<capture_files::Controls>> {
    FILES.with(|s| s.borrow().upgrade())
}

pub(super) fn saved() -> Settings {
    vanta_core::paths::data_dir()
        .map(|d| vanta_core::settings::load_settings(&d))
        .unwrap_or_default()
}

/// Saves a change of the settings; the page follows.
pub(super) fn save(change: impl FnOnce(&mut Settings)) {
    let Some(dir) = vanta_core::paths::data_dir() else {
        return;
    };
    let mut s = vanta_core::settings::load_settings(&dir);
    change(&mut s);
    if let Err(e) = vanta_core::settings::persist_settings(&dir, &s) {
        super::toasts::unsaved("capture page", &e);
    }
    crate::recorder_host::settings_changed();
    shown_again();
}

/// The encoders the page is made for.
pub(super) fn has() -> Vec<Able> {
    let pc = shown().and_then(|c| c.pc.clone());
    pc.map(|p| p.has).unwrap_or_default()
}

/// Saves a change of one option: what the page shows, but for it, is the
/// user's own from now on.
fn save_own(change: impl FnOnce(&mut Video, &Settings)) {
    // Which codec a preset means is not known before the card has answered:
    // H.264 would be kept for good.
    let Some(pc) = shown().and_then(|c| c.pc.clone()) else {
        return;
    };
    save(|s| {
        let mut v = wanted(s, &pc.has);
        change(&mut v, s);
        capture_video::keep(s, v);
    });
}

/// The page shows what is saved again (its own change, a backup's), and
/// the panel.
pub fn shown_again() {
    let s = saved();
    super::capture_panel::settings_changed(&s);
    capture_test::follow();
    if let Some(Err(e)) = shown().map(|c| c.show(&s)) {
        log(&e);
    }
    if let Some(Err(e)) = sources().map(|c| c.show(&s)) {
        log(&e);
    }
    if let Some(Err(e)) = sound().map(|c| c.show(&s)) {
        log(&e);
    }
    let replay = REPLAY.with(|r| r.borrow().upgrade());
    if let Some(Err(e)) = replay.map(|c| c.show(&s)) {
        log(&e);
    }
    if let Some(Err(e)) = files().map(|c| c.show(&s)) {
        log(&e);
    }
    let control = CONTROL.with(|r| r.borrow().upgrade());
    if let Some(Err(e)) = control.map(|c| c.show(&s)) {
        log(&e);
    }
    let over = OVER.with(|r| r.borrow().upgrade());
    if let Some(Err(e)) = over.map(|c| c.show(&s)) {
        log(&e);
    }
    let shots = SHOTS.with(|r| r.borrow().upgrade());
    if let Some(Err(e)) = shots.map(|c| c.show(&s)) {
        log(&e);
    }
    if let Some(Err(e)) = capture_inside::shown().map(|c| c.show(&s)) {
        log(&e);
    }
    show_running();
}

fn show_running() {
    if let Some(running) = RUNNING.with(|r| r.borrow().upgrade()) {
        running.show();
    }
}

/// Which rows of [`Plain`] and of [`Advanced`] show with a rate of this
/// way.
fn rows_for(rate: Rate) -> [[bool; 5]; 2] {
    let constant = kind_of(rate) == 0;
    let plain = [true, true, true, constant, true];
    [plain, [true, true, constant, !constant, true]]
}

impl Controls {
    /// What this PC makes of `v` now.
    fn made(&self, v: Video) -> Video {
        match &self.pc {
            Some(pc) => v.made_by(&pc.has, pc.bright),
            None => v,
        }
    }

    fn show(&self, s: &Settings) -> Result<()> {
        let has = self.pc.as_ref().map(|p| p.has.as_slice());
        let has = has.unwrap_or_default();
        for (p, tile, [facts, takes]) in &self.cards {
            tile.set_chosen(*p == preset(s))?;
            let v = self.made(of_preset(*p, s, has));
            let (said, room) = self.told(&v, s);
            facts.set_text(&said)?;
            takes.set_text(&room)?;
            // The room it takes is all that it does not say itself.
            let about = PRESETS.iter().find(|(q, ..)| q == p).map_or("", |x| x.2);
            tile.set_description(&format!("{} {said}, {room}", tr(about)));
        }
        let asked = wanted(s, has);
        let v = self.made(asked);
        self.show_minute(&v, s)?;
        self.show_codec(&asked, &v)?;

        let (row, size) = &self.plain.size;
        size.select(nearest(&HEIGHTS, v.max_height))?;
        row.set_text(tr("Resolution"), Some(&self.size_words(&v)))?;
        let (row, fps) = &self.plain.fps;
        fps.select(nearest(&RATES, v.fps))?;
        row.set_text(tr("Frame rate"), Some(&self.fps_words(&v)))?;

        let kind = kind_of(v.rate);
        let (row, select) = &self.advanced.kind;
        select.set_chosen(Some(kind))?;
        row.set_text(tr("Rate control"), Some(self.or_asking(KINDS[kind].1)))?;
        if let Rate::Quality(q) = v.rate {
            let (row, level) = &self.plain.level;
            let i = level_of(q);
            level.select(i)?;
            row.set_text(tr("Picture quality"), Some(self.or_asking(LEVELS[i].2)))?;
            self.advanced.quality.1.set_value(slid(q))?;
        } else {
            let bitrate = &self.advanced.bitrate.1;
            bitrate.set_value(f64::from(s.capture_bitrate))?;
        }
        self.preview(&v, s)?;
        let (row, key) = &self.advanced.key;
        key.set_value(f64::from(v.key_secs))?;
        let says = key_words(v.key_secs);
        let says = self.pc.as_ref().map_or(asking(), |_| says.as_str());
        row.set_text(tr("Key frame interval"), Some(says))?;
        self.show_hdr(&asked, &v)?;
        // The rows of the way chosen; each as high as its words need now.
        let groups = [&self.plain.group, &self.advanced.group].map(Clone::clone);
        self.cx.change_tree(move |tree| {
            for (group, rows) in groups.iter().zip(rows_for(v.rate)) {
                if let Err(e) = group.show_only(tree, &rows) {
                    log(&e);
                }
            }
        });
        Ok(())
    }

    /// What a control says, or why it is grey until the card has answered.
    fn or_asking(&self, says: &'static str) -> &'static str {
        if self.pc.is_some() {
            tr(says)
        } else {
            asking()
        }
    }

    /// What a video comes to on this PC, and the room a minute takes.
    fn told(&self, v: &Video, s: &Settings) -> (String, String) {
        let Some(pc) = &self.pc else {
            return (String::new(), String::new());
        };
        let ((_, h), fps) = pc.output(v);
        let what = trf("{}p, {} FPS, {}", &[&h, &fps, &codec_words(v.codec).0]);
        (what, trf("{} a minute", &[&room(minute(pc, v, s))]))
    }

    fn show_minute(&self, v: &Video, s: &Settings) -> Result<()> {
        let (row, value) = &self.plain.minute;
        let (says, takes) = match &self.pc {
            Some(pc) => {
                let (size, fps) = pc.output(v);
                let what: [&dyn std::fmt::Display; 3] =
                    [&pixels(size), &fps, &codec_words(v.codec).0];
                (
                    trf("{}, {} frames a second, {}.", &what),
                    room(minute(pc, v, s)),
                )
            }
            None => (asking().to_owned(), String::new()),
        };
        value.set_text(&takes)?;
        row.set_fact(&takes);
        row.set_text(tr("A minute of a game"), Some(&says))
    }

    fn show_codec(&self, asked: &Video, v: &Video) -> Result<()> {
        let (row, select) = &self.advanced.codec;
        // In HDR the video is in another where the one chosen can't.
        let chosen = if v.hdr { asked.codec } else { v.codec };
        select.set_chosen(self.codecs.iter().position(|c| *c == chosen))?;
        select.set_enabled(self.codecs.len() > 1)?;
        let says = match &self.pc {
            None => asking().to_owned(),
            Some(pc) if pc.has.is_empty() => tr("All the processor can make.").to_owned(),
            Some(_) if v.hdr && v.codec != chosen => trf(
                "Your screen is in HDR, which this one can't hold: its videos are in {}.",
                &[&codec_words(v.codec).0],
            ),
            Some(_) => tr(codec_words(chosen).1).to_owned(),
        };
        row.set_text(tr("Codec"), Some(&says))
    }

    fn size_words(&self, v: &Video) -> String {
        let Some(pc) = &self.pc else {
            return asking().to_owned();
        };
        let (size, _) = pc.output(v);
        let words = match (size.1 < pc.size.1 & !1, pc.part) {
            (true, false) => "Your screen is scaled down to {}.",
            (false, false) => "As large as your screen: {}.",
            (true, true) => "What you chose is scaled down to {}.",
            (false, true) => "As large as what you chose: {}.",
        };
        trf(words, &[&pixels(size)])
    }

    fn fps_words(&self, v: &Video) -> String {
        let Some(pc) = &self.pc else {
            return asking().to_owned();
        };
        fps_says(v.fps, pc.refresh)
    }

    fn show_hdr(&self, asked: &Video, v: &Video) -> Result<()> {
        let (row, toggle) = &self.plain.hdr;
        let able = |pc: &Pc| pc.has.iter().any(|a| a.deep);
        let says = match &self.pc {
            None => asking().to_owned(),
            Some(pc) if !able(pc) => {
                tr("This PC's graphics card can't make HDR videos.").to_owned()
            }
            Some(_) if !asked.hdr => {
                tr("Off: an HDR screen's light is brought down to what every screen shows.")
                    .to_owned()
            }
            Some(_) if v.hdr => trf(
                "Your screen is in HDR and so are its videos, in {}; they look right on HDR screens only.",
                &[&codec_words(v.codec).0],
            ),
            Some(_) => tr("Your screen isn't in HDR now. Once it is, so are its videos.").to_owned(),
        };
        toggle.set_on(asked.hdr && self.pc.as_ref().is_none_or(able))?;
        toggle.set_enabled(self.pc.as_ref().is_some_and(able))?;
        row.set_text(tr("Record in HDR"), Some(&says))
    }

    /// What the sliders say beside them, and the room a minute takes, for
    /// `v`, saved or not yet.
    fn preview(&self, v: &Video, s: &Settings) -> Result<()> {
        let takes = |words: String| match &self.pc {
            Some(pc) => trf("{}: {} a minute.", &[&words, &room(minute(pc, v, s))]),
            None => asking().to_owned(),
        };
        match v.rate {
            Rate::Quality(q) => self.advanced.quality.0.set_text(
                tr("Quality number"),
                Some(&takes(trf("CQ {} of {}, 1 is the best", &[&q, &LEAST]))),
            )?,
            Rate::Constant(b) | Rate::Variable(b) => self.advanced.bitrate.0.set_text(
                tr("Bitrate"),
                Some(&takes(megabits(f64::from(b / 1_000_000)))),
            )?,
        }
        self.show_minute(v, s)
    }

    /// The page follows a slider before its change is saved.
    fn follow(&self, rate: impl Fn(Rate) -> Rate) {
        let s = saved();
        let mut v = wanted(&s, &has());
        v.rate = rate(v.rate);
        if let Err(e) = self.preview(&self.made(v), &s) {
            log(&e);
        }
    }
}

/// What `fps` frames a second are (0: the screen's own) on a screen that
/// shows `shows`.
fn fps_says(fps: u32, shows: u32) -> String {
    match fps {
        // The encoders take no more, however fast the screen is.
        0 if shows > FPS.1 => trf(
            "Your screen shows {} a second, and videos have {} at the most.",
            &[&shows, &FPS.1],
        ),
        0 => trf("As many as your screen shows: {}.", &[&shows]),
        n if n > shows => trf(CAPTION_FASTER, &[&shows]),
        _ => tr("More is smoother, in larger files.").to_owned(),
    }
}

/// Why it is not known yet what this PC can do.
fn asking() -> &'static str {
    if capture_video::failed() {
        tr("The recorder didn't answer. An antivirus may be holding it back.")
    } else {
        tr("Asking your graphics card what it can do…")
    }
}

/// Where the slider is for the quality `q`: the best at its end.
fn slid(q: u8) -> f64 {
    f64::from(LEAST + BEST - q.clamp(BEST, LEAST))
}

/// The quality the slider is at.
fn quality_at(v: f64) -> u8 {
    LEAST + BEST - (v.round() as u8).clamp(BEST, LEAST)
}

fn megabits(n: f64) -> String {
    trf("{} Mb/s", &[&format!("{n:.0}")])
}

fn key_words(secs: u32) -> String {
    trn(
        "A whole picture every {} seconds. Trims start at one; fewer make smaller files.",
        u64::from(secs),
        &[&secs],
    )
}

/// The page's options, for the settings window.
pub fn content() -> Content {
    Rc::new(|b, frames: &Making, index: &mut Index<Spot>| {
        let page = pages::capture();
        let Some(frame) = frames.get(page) else {
            return Ok(());
        };
        build(b, frame, page, index)
    })
}

/// The window's index and the page's place in it.
pub(super) struct Spots<'a> {
    page: usize,
    frame: &'a Frame,
    index: &'a mut Index<Spot>,
}

impl Spots<'_> {
    fn add(&mut self, name: &str, row: NodeId, control: NodeId) {
        self.index.add(
            name,
            arabic(name),
            (PAGE, arabic(PAGE)),
            Spot {
                page: self.page,
                row,
                scroll: Some(self.frame.scroll().clone()),
                control: Some(control),
            },
        );
    }

    /// A row named `name`, in the index, whose control is `control`. Its
    /// words come with the settings ([`Controls::show`]).
    pub(super) fn row(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        control: NodeId,
    ) -> Result<SettingRow> {
        let cx = Rc::clone(b.cx());
        let trailing = Trailing::Control(control);
        let row = SettingRow::new(&cx, b.tree(), None, tr(name), Some(" "), trailing)?;
        self.add(name, row.node(), control);
        // Its words say what is chosen, not only what the control is.
        Ok(row.wrap(b.tree()).told())
    }

    /// A row with a switch, which is set with the settings.
    pub(super) fn switch(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        caption: &str,
    ) -> Result<(SettingRow, Toggle)> {
        let cx = Rc::clone(b.cx());
        let toggle = Toggle::new(&cx, b.tree(), "")?;
        let node = toggle.node();
        let trailing = Trailing::Toggle(toggle.clone());
        let row =
            SettingRow::new(&cx, b.tree(), None, tr(name), Some(caption), trailing)?.wrap(b.tree());
        self.add(name, row.node(), node);
        Ok((row, toggle))
    }

    /// A row that says something, shown by `value` at its end.
    pub(super) fn fact(
        &mut self,
        b: &mut Builder,
        name: &'static str,
        value: NodeId,
    ) -> Result<SettingRow> {
        let cx = Rc::clone(b.cx());
        let trailing = Trailing::Control(value);
        let row = SettingRow::new(&cx, b.tree(), None, tr(name), Some(" "), trailing)?;
        self.add(name, row.node(), row.node());
        Ok(row.wrap(b.tree()).fact(""))
    }
}

/// The page says what the recorder does now.
pub(super) fn recorder_changed() {
    capture_test::follow();
    let s = saved();
    let replay = REPLAY.with(|r| r.borrow().upgrade());
    let shown = [
        replay.map(|c| c.show(&s)),
        sound().map(|c| c.show(&s)),
        files().map(|c| c.show(&s)),
    ];
    for e in shown.into_iter().flatten().filter_map(Result::err) {
        log(&e);
    }
    show_running();
}

/// The page is made again: this PC, or what is listed, is other than it was
/// made for.
pub(super) fn again() {
    if let Some(window) = super::App::running().and_then(|a| a.settings()) {
        window.again(PAGE);
    }
}

fn build(b: &mut Builder, frame: &Frame, page: usize, index: &mut Index<Spot>) -> Result<()> {
    if parts::say(b, frame.groups(), Part::Capture)? {
        return Ok(());
    }
    let cx = Rc::clone(b.cx());
    let s = saved();
    let pc = capture_video::pc();
    capture_video::read(&cx.ui, again);
    capture_files::ask_again();
    let mut spots = Spots { page, frame, index };

    let all = b.tree().add(
        columns(space::CARD_GAP),
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..Props::default()
        },
    );
    b.tree().append(frame.groups(), all);
    let software = pc.as_ref().is_some_and(|p| p.has.is_empty());
    if software {
        let (height, fps) = SOFTWARE;
        let text = trf(
            "This PC's graphics card can't make videos, so the processor does: {}p at {} frames a second at most.",
            &[&height, &fps],
        );
        let banner = Banner::new(&cx, b.tree(), Tone::Warn, &text, None)?;
        over_all(b.tree(), banner.node());
        b.tree().append(all, banner.node());
        b.still(banner);
    }
    let running = Rc::new(running(b, all, usize::from(software))?);
    running.show();
    RUNNING.with(|r| *r.borrow_mut() = Rc::downgrade(&running));
    b.keep(running);
    let column = part(b, all, "Sources");
    let sources = Rc::new(capture_sources::build(b, column, &mut spots)?);
    sources.show(&s)?;
    SOURCES.with(|s| *s.borrow_mut() = Rc::downgrade(&sources));
    b.keep(sources);

    let column = part(b, all, "Quality");
    let cards = cards(b, column, &mut spots)?;
    let plain = plain(b, column, &mut spots, pc.as_ref())?;

    let column = part(b, all, "Audio");
    let sound = Rc::new(capture_sound::build(b, column, &mut spots)?);
    sound.show(&s)?;
    SOUND.with(|s| *s.borrow_mut() = Rc::downgrade(&sound));
    b.keep(sound);

    let column = part(b, all, "Instant replay");
    let replay = Rc::new(capture_replay::build(b, column, &mut spots)?);
    replay.show(&s)?;
    REPLAY.with(|s| *s.borrow_mut() = Rc::downgrade(&replay));
    b.keep(replay);

    let column = part(b, all, "Files");
    let files = Rc::new(capture_files::build(b, column, &mut spots)?);
    files.show(&s)?;
    FILES.with(|s| *s.borrow_mut() = Rc::downgrade(&files));
    b.keep(files);
    let shots = Rc::new(capture_shots::build(b, column, &mut spots)?);
    shots.show(&s)?;
    SHOTS.with(|s| *s.borrow_mut() = Rc::downgrade(&shots));
    b.keep(shots);

    let column = part(b, all, "Extras");
    let control = Rc::new(capture_control::build(b, column, &mut spots)?);
    control.show(&s)?;
    CONTROL.with(|s| *s.borrow_mut() = Rc::downgrade(&control));
    b.keep(control);

    let over = Rc::new(capture_over::build(b, column, &mut spots, &s)?);
    over.show(&s)?;
    OVER.with(|s| *s.borrow_mut() = Rc::downgrade(&over));
    b.keep(over);

    let column = part(b, all, "Advanced");
    let codecs = codecs(pc.as_ref());
    let advanced = advanced(b, column, &mut spots, &codecs, pc.is_some())?;
    let controls = Rc::new(Controls {
        cx,
        pc,
        codecs,
        cards,
        plain,
        advanced,
    });
    controls.show(&s)?;
    SHOWN.with(|s| *s.borrow_mut() = Rc::downgrade(&controls));
    b.keep(controls);
    if let Some(inside) = capture_inside::build(b, column, &mut spots)? {
        inside.show(&s)?;
        b.keep(inside);
    }
    capture_test::build(b, column, &mut spots)
}

/// The banners of [`Running`], shown by it.
fn running(b: &mut Builder, column: NodeId, at: usize) -> Result<Running> {
    let cx = Rc::clone(b.cx());
    let mut banner = |text| -> Result<Banner> {
        let banner = Banner::new(&cx, b.tree(), Tone::Info, tr(text), None)?;
        over_all(b.tree(), banner.node());
        b.still(banner.clone());
        Ok(banner)
    };
    let banners = [
        banner("You are recording. What you change of the video, the sound and the files counts from the next recording; only the volumes act at once.")?,
        banner("The instant replay is keeping the last moments. Changing its videos, its sound or its length starts it again from nothing: save what you want to keep first.")?,
    ];
    Ok(Running {
        cx,
        column,
        at,
        banners,
    })
}

/// A part of the page, in `all`: its name over what it holds.
fn part(b: &mut Builder, all: NodeId, name: &'static str) -> NodeId {
    let cx = Rc::clone(b.cx());
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::CARD_GAP)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(all, column);
    let heading = Label::new(&cx, b.tree(), tr(name), Style::TITLE, TEXT_PRIMARY).heading();
    b.tree().append(column, heading.node());
    b.still(heading);
    column
}

/// The presets' cards, two to a row.
fn cards(
    b: &mut Builder,
    column: NodeId,
    spots: &mut Spots,
) -> Result<Vec<(Preset, Tile, [Value; 2])>> {
    const COLUMNS: usize = 2;
    let cx = Rc::clone(b.cx());
    let grid = b.tree().add(
        Kind::Grid(
            Grid::new(vec![Track::Flex(1.0); COLUMNS]).gaps(space::CARD_GAP, space::CARD_GAP),
        ),
        Props::aligned(Align::Stretch, Align::Start),
    );
    b.tree().append(column, grid);
    spots.add("Quality", grid, grid);
    let mut cards = Vec::new();
    for (i, (preset, name, about)) in PRESETS.into_iter().enumerate() {
        let tile = Tile::new(&cx, b.tree(), tr(name), space::SCALE[1])?;
        let props = b.tree().props(tile.node());
        b.tree().set_props(
            tile.node(),
            Props {
                cell: GridCell::at(i / COLUMNS, i % COLUMNS),
                align: Some((Align::Stretch, Align::Stretch)),
                ..props
            },
        );
        b.tree().append(grid, tile.node());
        b.live(tile.clone());
        // Its name, and at the end of its line the room it takes.
        let line = b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
            Props::default(),
        );
        b.tree().append(tile.content(), line);
        let label = Label::new(&cx, b.tree(), tr(name), Style::BODY_STRONG, TEXT_PRIMARY).unread();
        b.tree().append(line, label.node());
        b.still(label);
        let takes = Value::new(&cx, b.tree(), "", Style::BODY, TEXT_PRIMARY)
            .unread()
            .at_end();
        let props = b.tree().props(takes.node());
        b.tree()
            .set_props(takes.node(), Props { flex: 1.0, ..props });
        b.tree().append(line, takes.node());
        b.still(takes.clone());
        let label = Label::new(&cx, b.tree(), tr(about), Style::CAPTION, TEXT_SECONDARY).unread();
        b.tree().append(tile.content(), label.node());
        b.still(label);
        // What it comes to here, at the card's foot, however long the
        // words above are.
        let rest = b.tree().add(Kind::Stack(Stack::column()), Props::flex(1.0));
        b.tree().append(tile.content(), rest);
        let facts = Value::new(&cx, b.tree(), "", Style::CAPTION, TEXT_SECONDARY).unread();
        b.tree().append(tile.content(), facts.node());
        b.still(facts.clone());
        tile.on_invoke(move || save(|s| s.capture_preset = preset.word().into()));
        cards.push((preset, tile, [facts, takes]));
    }
    Ok(cards)
}

/// The codecs to choose from on `pc`.
fn codecs(pc: Option<&Pc>) -> Vec<Codec> {
    match pc {
        Some(pc) if !pc.has.is_empty() => Codec::ALL
            .into_iter()
            .filter(|c| pc.has.iter().any(|a| a.codec == *c))
            .collect(),
        Some(_) => vec![Codec::H264],
        // The one that is saved, until the card has answered.
        None => vec![capture_video::wanted(&saved(), &[]).codec],
    }
}

/// The options of a preset one by one, in a card.
fn plain(b: &mut Builder, column: NodeId, spots: &mut Spots, pc: Option<&Pc>) -> Result<Plain> {
    let cx = Rc::clone(b.cx());
    // Nothing to choose from until the card has answered.
    let up_to = |n: u32, software: u32| {
        pc.is_some_and(|pc| !pc.has.is_empty() || (1..=software).contains(&n))
    };

    let widest = cx.measure(&trf("≈ {} MB", &[&"0000"]), Style::TITLE).ceil();
    let takes = Value::new(&cx, b.tree(), "", Style::TITLE, TEXT_PRIMARY)
        .unread()
        .at_end();
    let props = b.tree().props(takes.node());
    b.tree().set_props(
        takes.node(),
        Props {
            min: Size::new(widest, 0.0),
            max: Size::new(widest, props.max.h),
            ..props
        },
    );
    let minute = spots.fact(b, "A minute of a game", takes.node())?;

    let words = HEIGHTS.map(|h| match h {
        0 => tr("Native").to_owned(),
        h => trf("{}p", &[&h]),
    });
    let size = Segmented::new(
        &cx,
        b.tree(),
        tr("Resolution"),
        &words.each_ref().map(|w| w.as_str()),
        0,
    )?;
    for (i, h) in HEIGHTS.into_iter().enumerate() {
        size.set_enabled(i, up_to(h, SOFTWARE.0))?;
    }
    size.on_change(|i| save_own(|v, _| v.max_height = HEIGHTS[i]));
    let size = (spots.row(b, "Resolution", size.node())?, size);

    let words = RATES.map(|r| match r {
        0 => tr("Native").to_owned(),
        r => r.to_string(),
    });
    let fps = Segmented::new(
        &cx,
        b.tree(),
        tr("Frame rate"),
        &words.each_ref().map(|w| w.as_str()),
        1,
    )?;
    for (i, r) in RATES.into_iter().enumerate() {
        fps.set_enabled(i, up_to(r, SOFTWARE.1))?;
    }
    fps.on_change(|i| save_own(|v, _| v.fps = RATES[i]));
    let fps = (spots.row(b, "Frame rate", fps.node())?, fps);

    let level = Segmented::new(
        &cx,
        b.tree(),
        tr("Picture quality"),
        &LEVELS.map(|(_, n, _)| tr(n)),
        1,
    )?;
    for i in 0..LEVELS.len() {
        level.set_enabled(i, pc.is_some())?;
    }
    level.on_change(|i| save_own(|v, _| v.rate = Rate::Quality(LEVELS[i].0)));
    let level = (spots.row(b, "Picture quality", level.node())?, level);

    let hdr = spots.switch(b, "Record in HDR", " ")?;
    // No part of a preset: the one chosen stays.
    hdr.1.on_change(|on| save(|s| s.capture_hdr = on));

    let rows = vec![
        minute.clone(),
        size.0.clone(),
        fps.0.clone(),
        level.0.clone(),
        hdr.0.clone(),
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Quality"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.still(takes.clone());
    b.live(size.1.clone());
    b.live(fps.1.clone());
    b.live(level.1.clone());
    Ok(Plain {
        group,
        minute: (minute, takes),
        size,
        fps,
        level,
        hdr,
    })
}

/// How the encoder does it, in a card; `known`: the graphics card has
/// answered.
fn advanced(
    b: &mut Builder,
    column: NodeId,
    spots: &mut Spots,
    codecs: &[Codec],
    known: bool,
) -> Result<Advanced> {
    let cx = Rc::clone(b.cx());
    let layer = b.layer().clone();
    let names: Vec<String> = codecs.iter().map(|c| codec_words(*c).0.into()).collect();
    let codec = Select::new(&cx, &layer, b.tree(), tr("Codec"), &names, None)?;
    codec.on_change({
        let codecs = codecs.to_vec();
        move |i| {
            if let Some(c) = codecs.get(i).copied() {
                save_own(|v, _| v.codec = c);
            }
        }
    });
    let codec = (spots.row(b, "Codec", codec.node())?, codec);

    let kind = Select::new(
        &cx,
        &layer,
        b.tree(),
        tr("Rate control"),
        &KINDS.map(|(n, _)| tr(n).to_owned()),
        None,
    )?;
    // Turning to a way finds what it was set to.
    kind.on_change(|i| {
        save_own(|v, s| {
            let bits = s.capture_bitrate.saturating_mul(1_000_000);
            v.rate = match i {
                0 => Rate::Quality(s.capture_cq),
                1 => Rate::Constant(bits),
                _ => Rate::Variable(bits),
            };
        });
    });
    let kind = (spots.row(b, "Rate control", kind.node())?, kind);

    let quality = Slider::new(
        &cx,
        b.tree(),
        tr("Quality number"),
        Range {
            min: f64::from(BEST),
            max: f64::from(LEAST),
            value: slid(24),
            step: 1.0,
        },
    )?
    .default_value(slid(24))
    .format(|v| trf("CQ {}", &[&quality_at(v)]));
    quality.on_change(|v| {
        if let Some(c) = shown() {
            c.follow(|_| Rate::Quality(quality_at(v)));
        }
    });
    quality.on_settle(|v| save_own(|own, _| own.rate = Rate::Quality(quality_at(v))));
    let quality = (spots.row(b, "Quality number", quality.node())?, quality);

    let (min, max, step) = BITRATES;
    let bitrate = Slider::new(
        &cx,
        b.tree(),
        tr("Bitrate"),
        Range {
            min,
            max,
            value: 20.0,
            step,
        },
    )?
    .default_value(20.0)
    .format(megabits);
    bitrate.on_change(|v| {
        if let Some(c) = shown() {
            c.follow(|r| at_bitrate(r, v));
        }
    });
    bitrate.on_settle(|v| save_own(|own, _| own.rate = at_bitrate(own.rate, v)));
    let bitrate = (spots.row(b, "Bitrate", bitrate.node())?, bitrate);

    let key = Stepper::new(
        &cx,
        b.tree(),
        tr("Key frame interval"),
        Range {
            min: 1.0,
            max: KEY_MOST,
            value: 2.0,
            step: 1.0,
        },
    )?;
    key.on_change(|v| save_own(|own, _| own.key_secs = v.round() as u32));
    let key = (spots.row(b, "Key frame interval", key.node())?, key);
    kind.1.set_enabled(known)?;
    quality.1.set_enabled(known)?;
    bitrate.1.set_enabled(known)?;
    key.1.set_enabled(known)?;

    let rows = vec![
        codec.0.clone(),
        kind.0.clone(),
        quality.0.clone(),
        bitrate.0.clone(),
        key.0.clone(),
    ];
    let group = SettingGroup::new(&cx, b.tree(), tr("Advanced"), rows)?;
    b.tree().append(column, group.node());
    b.live(group.clone());
    b.live(codec.1.clone());
    b.live(kind.1.clone());
    b.live(quality.1.clone());
    b.live(bitrate.1.clone());
    b.live(key.1.clone());
    Ok(Advanced {
        group,
        codec,
        kind,
        quality,
        bitrate,
        key,
    })
}

/// `rate`'s way at `v` megabits a second.
fn at_bitrate(rate: Rate, v: f64) -> Rate {
    let bits = v.round() as u32 * 1_000_000;
    match rate {
        Rate::Constant(_) => Rate::Constant(bits),
        _ => Rate::Variable(bits),
    }
}

/// Runs `f` once what runs now is done (tests turn the page's PC over).
pub fn read_again() {
    let Some(ui) = shown().map(|c| Rc::clone(&c.cx.ui)) else {
        return;
    };
    let later = ui.after(Duration::ZERO, {
        let ui = Rc::clone(&ui);
        move || capture_video::read(&ui, again)
    });
    if let Err(e) = later {
        log(&e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_choice_is_shown() {
        assert_eq!(nearest(&RATES, 0), 3);
        assert_eq!(nearest(&RATES, 144), 2);
        assert_eq!(nearest(&RATES, 15), 0);
        assert_eq!(nearest(&HEIGHTS, 0), 0);
        assert_eq!(nearest(&HEIGHTS, 900), 2);
        for (i, (q, ..)) in LEVELS.iter().enumerate() {
            assert_eq!(level_of(*q), i);
        }
        assert_eq!((level_of(51), level_of(28), level_of(1)), (0, 0, 3));
    }

    /// "Native" promised 360 frames a second, and videos had 240.
    #[test]
    fn native_is_no_more_than_a_video_can_have() {
        assert_eq!(fps_says(0, 144), "As many as your screen shows: 144.");
        assert_eq!(fps_says(0, FPS.1), "As many as your screen shows: 240.");
        let capped = "Your screen shows 360 a second, and videos have 240 at the most.";
        assert_eq!(fps_says(0, 360), capped);
        assert!(fps_says(120, 60).starts_with("Your screen shows 60 a second:"));
        assert_eq!(fps_says(60, 60), "More is smoother, in larger files.");
    }

    #[test]
    fn a_change_is_told_of_while_there_is_something_it_leaves_or_ends() {
        assert_eq!(said_while(State::Recording), said_while(State::Held));
        assert_eq!(said_while(State::Keeping), said_while(State::Paused));
        assert_ne!(said_while(State::Recording), said_while(State::Keeping));
        assert_eq!(said_while(State::Waiting), None);
    }

    #[test]
    fn the_slider_goes_up_to_the_best() {
        assert_eq!((slid(LEAST), slid(BEST)), (1.0, 51.0));
        for q in BEST..=LEAST {
            assert_eq!(quality_at(slid(q)), q);
        }
    }

    #[test]
    fn room_is_said_no_finer_than_it_is_known() {
        assert_eq!(room(143), "≈ 140 MB");
        assert_eq!(room(37), "≈ 35 MB");
        assert_eq!(room(996), "≈ 1000 MB");
        assert_eq!(room(1249), "≈ 1.2 GB");
    }
}
