//! The player (`05` C8), in the gallery's window: a clip or a recording
//! with its timeline ([`super::capture_timeline`]), or a screenshot; what
//! can be done with it over it, how it plays under it. A part of a video
//! is cut out here too: the two handles on the timeline go round it, it
//! plays over and over, and [`super::capture_host::trim`] makes a file of
//! it.
//!
//! Windows' own player plays it ([`MediaPlayer`]), its picture a surface
//! among the window's. The file is read on a thread first: how long it is
//! and what was marked in it, or a screenshot's picture.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_capture::movie::Movie;
use vanta_capture::shelf::Shot;
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Insets, Kind, NodeId, Props, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{radius, space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::EmptyState;
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::picture::{draw_pixels, Pixels};
use vanta_ui::widgets::range::Slider;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::status::Chip;
use vanta_ui::widgets::{Context, Range, Widget};
use vanta_ui::{Poster, Ui};
use windows::core::{Result, HSTRING};
use windows::Foundation::{Size as WinSize, TimeSpan, TypedEventHandler};
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlayer, MediaPlayerSurface};
use windows::Storage::Streams::IRandomAccessStream;
use windows::UI::Composition::{CompositionStretch, SpriteVisual};
use windows_numerics::Vector2;

use super::capture_frames::{self, Watch};
use super::capture_shelf::{clock, length_words, time_words};
use super::capture_tile::kind_and_size;
use super::capture_timeline::{Moved, Timeline, SECOND};
use super::weather_pop::isolated;
use super::{capture_host, capture_shelf, theme, theme_media};
use crate::i18n::{tr, trf};

/// How often the timeline is told where the video is while it plays.
const TICK: Duration = Duration::from_millis(33);
/// The volume's slider.
const VOLUME: f32 = 96.0;
/// A screenshot's longest edge as it is read, and its pixels at most.
const SIDE: u32 = 4096;
const MOST: u64 = 512 * 1024 * 1024;

/// What is in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// How long it is and its marks, 100 ns.
    Video { long: i64, marks: Vec<i64> },
    /// Its size, and its pixels.
    Picture(u32, u32, Vec<u8>),
    /// It cannot be read.
    Nothing,
}

/// Tests: what is in a file. Nothing plays then; its picture is the one of
/// [`capture_frames::use_fake`].
pub type Fake = Rc<dyn Fn(&Path) -> Read>;

thread_local! {
    static FAKE: RefCell<Option<Fake>> = const { RefCell::new(None) };
    /// The player on show, with its number: its events come from others'
    /// threads.
    static NOW: RefCell<(u64, Weak<Inner>)> = const { RefCell::new((0, Weak::new())) };
    /// How loud it plays, and whether at all, for as long as VANTA runs.
    static LOUD: Cell<(f64, bool)> = const { Cell::new((1.0, true)) };
}

/// Tests: files hold what `fake` says.
pub fn use_fake(fake: Option<Fake>) {
    FAKE.with(|f| *f.borrow_mut() = fake);
}

fn is_faked() -> bool {
    FAKE.with(|f| f.borrow().is_some())
}

/// Has `done` told what is in `file`, read on a thread.
pub fn read(ui: &Ui, file: PathBuf, done: impl FnOnce(Read) + Send + 'static) {
    if let Some(fake) = FAKE.with(|f| f.borrow().clone()) {
        return done(fake(&file));
    }
    let Ok(poster) = ui.poster() else {
        return;
    };
    let reads = move || {
        let read = look(&file).unwrap_or(Read::Nothing);
        poster.post(move || done(read));
    };
    let started = std::thread::Builder::new()
        .name("gallery-reads".into())
        .spawn(reads);
    if let Err(e) = started {
        crate::log::error("gallery", &e);
    }
}

fn look(file: &Path) -> Option<Read> {
    if vanta_capture::shot::is_picture(file) {
        let bytes = std::fs::read(file).ok()?;
        let _com = crate::desktop_icons::Com::new();
        let p = vanta_shell::imagery::photo(&bytes, SIDE, MOST)?;
        return Some(Read::Picture(p.width, p.height, p.bgra));
    }
    let movie = Movie::open(std::fs::File::open(file).ok()?).ok()?;
    Some(Read::Video {
        long: movie.long(),
        marks: movie.marks().to_vec(),
    })
}

/// What the player asks of the gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    /// The gallery again.
    Back,
    Favourite(bool),
    Copy,
    Folder,
    Open,
    Delete,
}

#[derive(Clone)]
pub struct Player(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    shot: Shot,
    number: u64,
    /// How long the video is; none of a screenshot.
    long: Option<i64>,
    video: RefCell<Option<Video>>,
    stage: PreviewStage,
    timeline: Option<Timeline>,
    watch: RefCell<Option<Watch>>,
    foot: Option<Foot>,
    /// Whether it is a favourite.
    star: Chip,
    /// It plays, as far as the user is concerned.
    plays: Cell<bool>,
    /// It played when the user took hold of the timeline.
    resumes: Cell<Option<bool>>,
    /// Another tick's time begins.
    turn: Cell<u64>,
    /// Why nothing plays: another app may play it.
    refused: Cell<bool>,
}

/// What is under the timeline.
struct Foot {
    holder: NodeId,
    plays: (NodeId, Button, Value),
    cuts: (NodeId, Value, Toggle, Button),
    cancel: Button,
    trim: Button,
}

/// A video as Windows plays it.
struct Video {
    player: MediaPlayer,
    stream: IRandomAccessStream,
    sprite: SpriteVisual,
    surface: RefCell<Option<MediaPlayerSurface>>,
    /// A seek is under way, and where to go next.
    seeks: Cell<bool>,
    next: Cell<Option<i64>>,
}

impl Drop for Video {
    fn drop(&mut self) {
        // The file is let go of now: it may be about to be deleted.
        let _ = self.player.Pause();
        let _ = self.player.Close();
        let _ = self.stream.Close();
    }
}

/// Runs `f` on the player on show, if it is still number `number`.
fn now(number: u64, f: impl FnOnce(&Rc<Inner>) -> Result<()>) {
    let me = NOW.with(|n| {
        let n = n.borrow();
        (n.0 == number).then(|| n.1.upgrade()).flatten()
    });
    if let Some(me) = me {
        if let Err(e) = f(&me) {
            crate::log::error("player", &e);
        }
    }
}

type Says = fn(&Rc<Inner>) -> Result<()>;

/// An event of the player, told on this thread.
fn told(poster: &Poster, number: u64, says: Says) -> impl Fn() + Send + 'static {
    let poster = poster.clone();
    move || {
        poster.post_quiet(move || now(number, says));
    }
}

impl Video {
    fn open(cx: &Rc<Context>, file: &Path, number: u64) -> Result<Self> {
        let ui = &cx.ui;
        let player = MediaPlayer::new()?;
        // Not one of Windows' media sessions (its flyout, the island's
        // media page).
        player.CommandManager()?.SetIsEnabled(false)?;
        player.SetAutoPlay(false)?;
        let (loud, on) = LOUD.get();
        player.SetVolume(loud)?;
        player.SetIsMuted(!on)?;
        let poster = ui.poster()?;
        let says = told(&poster, number, |me| me.opened());
        player.MediaOpened(&TypedEventHandler::new(move |_, _| {
            says();
            Ok(())
        }))?;
        let says = told(&poster, number, |me| me.ended());
        player.MediaEnded(&TypedEventHandler::new(move |_, _| {
            says();
            Ok(())
        }))?;
        let says = told(&poster, number, |me| me.refused());
        player.MediaFailed(&TypedEventHandler::new(move |_, _| {
            says();
            Ok(())
        }))?;
        let says = told(&poster, number, |me| me.sought());
        let session = player.PlaybackSession()?;
        session.SeekCompleted(&TypedEventHandler::new(move |_, _| {
            says();
            Ok(())
        }))?;
        let stream = theme::file_stream(file)?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let kind = HSTRING::from(theme_media::content_type(&name));
        player.SetSource(&MediaSource::CreateFromStream(&stream, &kind)?)?;
        let sprite = ui.compositor().CreateSpriteVisual()?;
        sprite.SetRelativeSizeAdjustment(Vector2 { X: 1.0, Y: 1.0 })?;
        Ok(Self {
            player,
            stream,
            sprite,
            surface: RefCell::default(),
            seeks: Cell::new(false),
            next: Cell::new(None),
        })
    }

    fn at(&self) -> i64 {
        let at = self.player.PlaybackSession().and_then(|s| s.Position());
        at.map_or(0, |t| t.Duration)
    }

    /// Goes to `at`, once a seek that is under way is done.
    fn seek(&self, at: i64) -> Result<()> {
        if self.seeks.replace(true) {
            self.next.set(Some(at));
            return Ok(());
        }
        let session = self.player.PlaybackSession();
        let begun = session.and_then(|s| s.SetPosition(TimeSpan { Duration: at }));
        if begun.is_err() {
            // Nothing will say that it is done.
            self.seeks.set(false);
        }
        begun
    }

    /// Its picture as large as it shows in `room` (pixels), of its own
    /// shape: scaled once, by Windows' player.
    fn fit(&self, room: (f32, f32)) -> Result<()> {
        let session = self.player.PlaybackSession()?;
        let (w, h) = (session.NaturalVideoWidth()?, session.NaturalVideoHeight()?);
        let (w, h) = (w as f32, h as f32);
        if w < 1.0 || h < 1.0 || room.0 < 1.0 || room.1 < 1.0 {
            return Ok(());
        }
        let k = (room.0 / w).min(room.1 / h).min(1.0);
        self.player.SetSurfaceSize(WinSize {
            Width: (w * k).round().max(1.0),
            Height: (h * k).round().max(1.0),
        })
    }
}

impl Inner {
    fn report(&self, r: Result<()>) {
        if let Err(e) = r {
            crate::log::error("player", &e);
        }
    }

    /// The room for the picture, pixels.
    fn room(&self) -> (f32, f32) {
        let (w, h) = self.stage.size();
        (w * self.cx.scale, h * self.cx.scale)
    }

    fn part(&self) -> Option<(i64, i64)> {
        self.timeline.as_ref().and_then(Timeline::part)
    }

    /// The video is open: its first picture shows, and it plays.
    fn opened(self: &Rc<Self>) -> Result<()> {
        let video = self.video.borrow();
        let Some(v) = video.as_ref() else {
            return Ok(());
        };
        v.fit(self.room())?;
        let c = self.cx.ui.compositor();
        let surface = v.player.GetSurface(c)?;
        let brush = c.CreateSurfaceBrushWithSurface(&surface.CompositionSurface()?)?;
        brush.SetStretch(CompositionStretch::Uniform)?;
        v.sprite.SetBrush(&brush)?;
        self.stage.content().Children()?.InsertAtTop(&v.sprite)?;
        *v.surface.borrow_mut() = Some(surface);
        // One asked for before may never be told as done.
        v.seeks.set(false);
        if let Some(at) = v.next.take() {
            self.report(v.seek(at));
        }
        drop(video);
        if self.part().is_some() {
            return Ok(());
        }
        self.play(true)
    }

    fn ended(self: &Rc<Self>) -> Result<()> {
        if let Some((from, _)) = self.part() {
            self.seek(from)?;
            return self.play(true);
        }
        self.play(false)?;
        if let (Some(t), Some(long)) = (&self.timeline, self.long) {
            t.set_at(long)?;
        }
        self.say_time()
    }

    /// Windows cannot play it.
    fn refused(self: &Rc<Self>) -> Result<()> {
        if !self.refused.replace(true) {
            self.video.borrow_mut().take();
            // Built again, it says so.
            super::capture_gallery::player_refused();
        }
        Ok(())
    }

    /// A seek is done: the one asked for meanwhile begins.
    fn sought(self: &Rc<Self>) -> Result<()> {
        let video = self.video.borrow();
        let Some(v) = video.as_ref() else {
            return Ok(());
        };
        v.seeks.set(false);
        match v.next.take() {
            Some(at) => v.seek(at),
            None => Ok(()),
        }
    }

    fn seek(&self, at: i64) -> Result<()> {
        match self.video.borrow().as_ref() {
            Some(v) => v.seek(at),
            None => Ok(()),
        }
    }

    /// Plays, or pauses.
    fn play(self: &Rc<Self>, on: bool) -> Result<()> {
        self.plays.set(on);
        if let Some(foot) = &self.foot {
            let (_, button, _) = &foot.plays;
            button.set_icon(if on { Icon::Pause } else { Icon::Play })?;
            button.set_description(if on { tr("Pause") } else { tr("Play") });
        }
        self.turn.set(self.turn.get() + 1);
        if let Some(v) = self.video.borrow().as_ref() {
            if on {
                v.player.Play()?;
            } else {
                v.player.Pause()?;
            }
        }
        if on && self.video.borrow().is_some() {
            self.tick(self.turn.get());
        }
        Ok(())
    }

    /// The button, or Space: from the start again at the end.
    fn toggle(self: &Rc<Self>) -> Result<()> {
        let on = !self.plays.get();
        if let (true, Some(t), Some(long)) = (on, &self.timeline, self.long) {
            let (from, until) = self.part().unwrap_or((0, long));
            let at = t.at();
            if at + SECOND / 10 >= until || at < from {
                t.set_at(from)?;
                self.seek(from)?;
            }
        }
        self.play(on)
    }

    /// The timeline follows the video.
    fn tick(self: &Rc<Self>, turn: u64) {
        if self.turn.get() != turn {
            return;
        }
        self.report(self.follow());
        let weak = Rc::downgrade(self);
        let next = self.cx.ui.after(TICK, move || {
            if let Some(me) = weak.upgrade() {
                me.tick(turn);
            }
        });
        self.report(next);
    }

    fn follow(self: &Rc<Self>) -> Result<()> {
        let at = {
            let video = self.video.borrow();
            let Some(v) = video.as_ref() else {
                return Ok(());
            };
            if v.seeks.get() {
                return Ok(());
            }
            v.at()
        };
        // A part plays over and over.
        if let Some((from, until)) = self.part() {
            if at >= until || at + SECOND < from {
                return self.seek(from);
            }
        }
        if let Some(t) = &self.timeline {
            t.set_at(at)?;
        }
        self.say_time()
    }

    fn say_time(&self) -> Result<()> {
        let (Some(t), Some(foot), Some(long)) = (&self.timeline, &self.foot, self.long) else {
            return Ok(());
        };
        foot.plays.2.set_text(&time_and_length(t.at(), long))
    }

    fn say_part(&self) -> Result<()> {
        let (Some((from, until)), Some(foot)) = (self.part(), &self.foot) else {
            return Ok(());
        };
        let [long, from, until] = part_in_seconds(from, until).map(length_words);
        let line = trf("{}, from {} to {}", &[&long, &from, &until]);
        foot.cuts.1.set_text(&line)
    }

    /// The user moved something on the timeline.
    fn moved(self: &Rc<Self>, moved: Moved) -> Result<()> {
        match moved {
            Moved::Part(..) => self.say_part(),
            Moved::To(at, done) => {
                if self.resumes.get().is_none() {
                    self.resumes.set(Some(self.plays.get()));
                    self.play(false)?;
                }
                self.seek(at)?;
                self.say_time()?;
                if done {
                    let resumes = self.resumes.take() == Some(true);
                    return self.play(resumes);
                }
                Ok(())
            }
        }
    }

    /// Shows the two handles, or takes them away.
    fn cut(self: &Rc<Self>, on: bool) -> Result<()> {
        let (Some(t), Some(foot), Some(long)) = (&self.timeline, &self.foot, self.long) else {
            return Ok(());
        };
        if on == t.part().is_some() {
            return Ok(());
        }
        t.set_part(on.then_some((0, long)))?;
        foot.trim.set_enabled(!on)?;
        let (holder, cuts) = (foot.holder, foot.cuts.0);
        self.cx.change_tree(move |tree| {
            if on {
                tree.append(holder, cuts);
            } else {
                tree.detach(cuts);
            }
        });
        self.say_part()?;
        self.play(false)
    }

    /// The focus goes to `node`, once that is laid out.
    fn to(&self, node: Option<NodeId>) -> Result<()> {
        self.cx.ui.after(Duration::ZERO, move || {
            if let (Some(window), true) = (super::capture_gallery::window(), node.is_some()) {
                window.focus(node, None);
            }
        })
    }

    fn to_trim(&self) -> Result<()> {
        self.to(self.foot.as_ref().map(|f| f.trim.node()))
    }

    /// Has a file made of the part.
    fn save(self: &Rc<Self>) -> Result<()> {
        if let (Some(part), Some(foot)) = (self.part(), &self.foot) {
            capture_host::trim(self.shot.path.clone(), part, foot.cuts.2.is_on());
        }
        self.cut(false)
    }
}

/// How long a part is, where it begins and where it ends, in whole seconds
/// that add up: the end of a whole video is as long as the video.
fn part_in_seconds(from: i64, until: i64) -> [u64; 3] {
    let near = |t: i64| ((t.max(0) + SECOND / 2) / SECOND) as u64;
    let (from, until) = (near(from), near(until));
    [until.saturating_sub(from), from, until]
}

/// "0:12 / 0:45".
fn time_and_length(at: i64, long: i64) -> String {
    let seconds = |t: i64| (t.max(0) / SECOND) as u64;
    let long = clock(seconds(long + SECOND / 2));
    isolated(&format!("{} / {long}", clock(seconds(at))))
}

impl Player {
    pub fn shot(&self) -> &Shot {
        &self.0.shot
    }

    /// Its button for the first focus.
    pub fn first(&self) -> Option<NodeId> {
        self.0.foot.as_ref().map(|f| f.plays.1.node())
    }

    pub fn timeline(&self) -> Option<&Timeline> {
        self.0.timeline.as_ref()
    }

    pub fn plays(&self) -> bool {
        self.0.plays.get()
    }

    pub fn toggle(&self) {
        self.0.report(self.0.toggle());
    }

    pub fn pause(&self) {
        if self.0.plays.get() {
            self.0.report(self.0.play(false));
        }
    }

    pub fn trims(&self) -> bool {
        self.0.part().is_some()
    }

    /// Shows whether it is a favourite.
    pub fn set_favourite(&self, on: bool) {
        self.0.report(self.0.star.set_on(on));
    }

    /// Shows the handles round a part, or takes them away.
    pub fn trim(&self, on: bool) {
        self.0.report(self.0.cut(on));
    }

    /// Lets go of the file: it may be about to be deleted.
    pub fn let_go(&self) {
        self.0.turn.set(self.0.turn.get() + 1);
        self.0.video.borrow_mut().take();
        self.0.watch.borrow_mut().take();
    }
}

/// Makes the player of `shot`, in which there is `read`; `trims`: ready to
/// cut a part out. Returns it, and the node to put in the tree.
pub fn build(
    b: &mut Builder,
    shot: &Shot,
    read: &Read,
    trims: bool,
    wishes: Rc<dyn Fn(Wish)>,
) -> Result<(Player, NodeId)> {
    let cx = Rc::clone(b.cx());
    let node = b.tree().add(
        Kind::Padding(Insets {
            start: space::PAGE_GUTTER,
            top: 0.0,
            end: space::PAGE_GUTTER,
            bottom: space::SCALE[6],
        }),
        Props::aligned(Align::Stretch, Align::Stretch),
    );
    let column = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Stretch)),
        Props::aligned(Align::Stretch, Align::Stretch),
    );
    b.tree().append(node, column);
    let (head, trim, star) = header(b, shot, matches!(read, Read::Video { .. }), &wishes)?;
    b.tree().append(column, head);

    let number = NOW.with(|n| n.borrow().0 + 1);
    let game = capture_shelf::game(&shot.path);
    let stage = PreviewStage::new(&cx, b.tree(), &game)?
        .rounded(radius::LG)?
        .dark()
        .filling(b.tree());
    // One of a single picture has no length: there is a part of it still.
    let long = match read {
        Read::Video { long, .. } => Some((*long).max(1)),
        _ => None,
    };
    if *read == Read::Nothing {
        let empty = cannot_play(b, &wishes)?;
        b.tree().append(column, empty);
    } else {
        let node = stage.node();
        b.tree().append(column, node);
        b.live(stage.clone());
    }

    // The frames under the pointer on the timeline, and along it.
    let holds: Rc<RefCell<Weak<Inner>>> = Rc::default();
    let mut timeline = None;
    let mut foot = None;
    if let Read::Video { long, marks } = read {
        let of = Rc::clone(&holds);
        let frame_at = Rc::new(move |share: f32| {
            let me = of.borrow().upgrade()?;
            let watch = me.watch.borrow();
            watch.as_ref()?.at(share)
        });
        let line = Timeline::new(&cx, b.tree(), *long, marks, frame_at)?;
        let node = line.node();
        b.tree().append(column, node);
        b.live(line.clone());
        let made = feet(b, *long, trim)?;
        b.tree().append(column, made.holder);
        timeline = Some(line);
        foot = Some(made);
    }

    let player = Player(Rc::new(Inner {
        cx: Rc::clone(&cx),
        shot: shot.clone(),
        number,
        long,
        video: RefCell::default(),
        stage,
        timeline,
        watch: RefCell::default(),
        foot,
        star,
        plays: Cell::new(false),
        resumes: Cell::new(None),
        turn: Cell::new(0),
        refused: Cell::new(false),
    }));
    *holds.borrow_mut() = Rc::downgrade(&player.0);
    NOW.with(|n| *n.borrow_mut() = (number, Rc::downgrade(&player.0)));
    b.keep(Rc::clone(&player.0) as Rc<dyn std::any::Any>);
    fill(&player.0, read)?;
    wire(&player.0);
    if trims {
        player.0.cut(true)?;
    }
    Ok((player, node))
}

/// Starts the video, or draws the picture.
fn fill(me: &Rc<Inner>, read: &Read) -> Result<()> {
    let ui = Rc::clone(&me.cx.ui);
    match read {
        Read::Nothing => Ok(()),
        Read::Picture(w, h, bgra) => paint(
            me,
            Rc::new(Pixels {
                width: *w,
                height: *h,
                bgra: bgra.clone(),
            }),
        ),
        Read::Video { .. } => {
            let weak = Rc::downgrade(me);
            let watch = capture_frames::watch(&ui, &me.shot.path, move || {
                let Some(me) = weak.upgrade() else {
                    return;
                };
                if let Some(t) = &me.timeline {
                    me.report(t.repaint());
                }
            });
            *me.watch.borrow_mut() = Some(watch);
            if is_faked() {
                let weak = Rc::downgrade(me);
                capture_frames::cover(&ui, &me.shot.path, move |cover| {
                    if let (Some(me), Some(p)) = (weak.upgrade(), &cover.picture) {
                        me.report(paint(&me, Rc::clone(p)));
                    }
                });
                return Ok(());
            }
            match Video::open(&me.cx, &me.shot.path, me.number) {
                Ok(video) => *me.video.borrow_mut() = Some(video),
                Err(e) => {
                    crate::log::error("player", &e);
                    let number = me.number;
                    let says = move || now(number, |me| me.refused());
                    ui.after(Duration::ZERO, says)?;
                }
            }
            Ok(())
        }
    }
}

/// Shows `pixels` on the stage, whole.
fn paint(me: &Rc<Inner>, pixels: Rc<Pixels>) -> Result<()> {
    me.stage.paint(move |dc, size| {
        let (w, h) = (pixels.width.max(1) as f32, pixels.height.max(1) as f32);
        // Never larger than it is: a small one stays sharp.
        let k = (size.w / w).min(size.h / h);
        let (w, h) = (w * k, h * k);
        let at = ((size.w - w) / 2.0, (size.h - h) / 2.0, w, h);
        draw_pixels(dc, &pixels, at)
    })
}

fn wire(me: &Rc<Inner>) {
    let weak = Rc::downgrade(me);
    me.stage.on_size(move |_| {
        if let Some(me) = weak.upgrade() {
            if let Some(v) = me.video.borrow().as_ref() {
                me.report(v.fit(me.room()));
            }
        }
    });
    if let Some(t) = &me.timeline {
        let weak = Rc::downgrade(me);
        t.on_moved(move |moved| {
            if let Some(me) = weak.upgrade() {
                me.report(me.moved(moved));
            }
        });
    }
    let Some(foot) = &me.foot else {
        return;
    };
    let does = |f: fn(&Rc<Inner>) -> Result<()>| {
        let weak = Rc::downgrade(me);
        move || {
            if let Some(me) = weak.upgrade() {
                me.report(f(&me));
            }
        }
    };
    foot.plays.1.on_invoke(does(|me| me.toggle()));
    foot.trim.on_invoke(does(|me| {
        me.cut(true)?;
        // Its button is off now: on to the part's beginning.
        me.to(me.timeline.as_ref().map(|t| t.nodes()[1]))
    }));
    foot.cuts.3.on_invoke(does(|me| {
        me.save()?;
        me.to_trim()
    }));
    foot.cancel.on_invoke(does(|me| {
        me.cut(false)?;
        me.to_trim()
    }));
}

/// The way back, what it is, and what can be done with it. Returns the row,
/// the button that begins a trim (a video's), and the star.
fn header(
    b: &mut Builder,
    shot: &Shot,
    is_video: bool,
    wishes: &Rc<dyn Fn(Wish)>,
) -> Result<(NodeId, Button, Chip)> {
    let cx = Rc::clone(b.cx());
    let row = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let icon = |b: &mut Builder, icon, name: &str| -> Result<Button> {
        let button = IconButton::new(&cx, b.tree(), icon, name, Variant::Ghost)?.large();
        b.tip(button.node(), name);
        b.live(button.clone());
        Ok(button)
    };
    let asks = |button: &Button, wish: Wish| {
        let wishes = Rc::clone(wishes);
        button.on_invoke(move || wishes(wish));
    };
    let back = icon(b, Icon::ChevronLeft, tr("Back to the gallery"))?;
    asks(&back, Wish::Back);
    b.tree().append(row, back.node());

    let words = b.tree().add(
        Kind::Stack(Stack::column()),
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    let title = capture_shelf::game(&shot.path);
    let day = capture_shelf::day_of(shot);
    let line = [day, time_words(shot.made), kind_and_size(shot)].join(" · ");
    let title = Label::new(&cx, b.tree(), title, Style::TITLE, TEXT_PRIMARY).heading();
    let line = Label::new(&cx, b.tree(), line, Style::CAPTION, TEXT_SECONDARY);
    for label in [title, line] {
        b.tree().append(words, label.node());
        b.still(label);
    }
    b.tree().append(row, words);

    let trim = Button::new(&cx, b.tree(), tr("Trim"), Variant::Secondary)?.icon(Icon::Scissors);
    if is_video {
        b.tree().append(row, trim.node());
        b.live(trim.clone());
    }
    let star = Chip::new(&cx, b.tree(), tr("Favourite"))?.on(shot.favourite);
    b.tip(star.node(), tr("A favourite is never deleted by itself."));
    b.tree().append(row, star.node());
    let tells = Rc::clone(wishes);
    star.on_change(move |on| tells(Wish::Favourite(on)));
    b.live(star.clone());
    let rest = [
        (Icon::Copy, tr("Copy the file"), Wish::Copy),
        (Icon::Folder, tr("Show in folder"), Wish::Folder),
        (Icon::Trash, tr("Delete"), Wish::Delete),
    ];
    for (which, name, wish) in rest {
        let button = icon(b, which, name)?;
        asks(&button, wish);
        b.tree().append(row, button.node());
    }
    Ok((row, trim, star))
}

/// What stands where the video would.
fn cannot_play(b: &mut Builder, wishes: &Rc<dyn Fn(Wish)>) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let room = b.tree().add(
        Kind::Overlay,
        Props {
            flex: 1.0,
            ..Props::aligned(Align::Stretch, Align::Stretch)
        },
    );
    let line = tr("VANTA can't show this file. Another app may.");
    let action = tr("Open in another app");
    let state = EmptyState::new(&cx, b.tree(), Icon::Video, line, action)?;
    let node = state.node();
    let props = b.tree().props(node);
    b.tree().set_props(
        node,
        Props {
            align: Some((Align::Center, Align::Center)),
            ..props
        },
    );
    b.tree().append(room, node);
    let wishes = Rc::clone(wishes);
    state.action().on_invoke(move || wishes(Wish::Open));
    b.live(state);
    Ok(room)
}

/// How it plays, and what is said of a part that is cut out.
fn feet(b: &mut Builder, long: i64, trim: Button) -> Result<Foot> {
    let cx = Rc::clone(b.cx());
    let row = |b: &mut Builder| {
        b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
            Props::aligned(Align::Stretch, Align::Start),
        )
    };
    let holder = b.tree().add(
        Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Stretch)),
        Props::aligned(Align::Stretch, Align::Start),
    );
    let plays = row(b);
    let play = IconButton::new(&cx, b.tree(), Icon::Play, tr("Play"), Variant::Primary)?.large();
    b.tree().append(plays, play.node());
    b.live(play.clone());
    let words = time_and_length(0, long);
    let time = Value::new(&cx, b.tree(), words, Style::BODY.number(), TEXT_SECONDARY);
    let node = time.node();
    b.tree().set_props(
        node,
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    b.tree().append(plays, node);
    b.still(time.clone());
    volume(b, plays)?;
    b.tree().append(holder, plays);

    let cuts = row(b);
    let said = Value::new(&cx, b.tree(), "", Style::BODY, TEXT_PRIMARY).status();
    let node = said.node();
    b.tree().set_props(
        node,
        Props {
            flex: 1.0,
            ..Props::default()
        },
    );
    b.tree().append(cuts, node);
    b.still(said.clone());
    let exact = Toggle::new(&cx, b.tree(), tr("Exact to the frame"))?.on(true);
    b.tip(
        exact.node(),
        tr("Without it the part begins a moment earlier, and is saved at once."),
    );
    b.tree().append(cuts, exact.node());
    b.live(exact.clone());
    let cancel = Button::new(&cx, b.tree(), tr("Cancel"), Variant::Secondary)?;
    b.tree().append(cuts, cancel.node());
    b.live(cancel.clone());
    let save = Button::new(&cx, b.tree(), tr("Save the part"), Variant::Primary)?;
    b.tree().append(cuts, save.node());
    b.live(save.clone());
    Ok(Foot {
        holder,
        plays: (plays, play, time),
        cuts: (cuts, said, exact, save),
        cancel,
        trim,
    })
}

/// How loud it plays.
fn volume(b: &mut Builder, row: NodeId) -> Result<()> {
    let cx = Rc::clone(b.cx());
    let (loud, on) = LOUD.get();
    let looks = |on: bool| {
        if on {
            (Icon::Volume2, tr("Mute"))
        } else {
            (Icon::VolumeX, tr("Unmute"))
        }
    };
    let (icon, name) = looks(on);
    let mute = IconButton::new(&cx, b.tree(), icon, name, Variant::Ghost)?.large();
    let range = Range {
        min: 0.0,
        max: 100.0,
        value: loud * 100.0,
        step: 1.0,
    };
    let slider = Slider::new(&cx, b.tree(), tr("Volume"), range)?
        .width(b.tree(), VOLUME)
        .format(|v| isolated(&format!("{}%", v.round())));
    b.tree().append(row, mute.node());
    b.tree().append(row, slider.node());
    b.live(mute.clone());
    b.live(slider.clone());
    let says = {
        let mute = mute.downgrade();
        move || {
            let (loud, on) = LOUD.get();
            let (icon, name) = looks(on);
            if let Some(mute) = mute.upgrade() {
                let _ = mute.set_icon(icon);
                mute.set_description(name);
            }
            let number = NOW.with(|n| n.borrow().0);
            now(number, |me| match me.video.borrow().as_ref() {
                Some(v) => {
                    v.player.SetVolume(loud)?;
                    v.player.SetIsMuted(!on)
                }
                None => Ok(()),
            });
        }
    };
    let says = Rc::new(says);
    let told = Rc::clone(&says);
    slider.on_change(move |v| {
        LOUD.set((v / 100.0, v > 0.0));
        told();
    });
    mute.on_invoke(move || {
        let (loud, on) = LOUD.get();
        LOUD.set((loud, !on));
        says();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_s_seconds_add_up() {
        let tenths = |t: i64| t * SECOND / 10;
        // A whole video of 15.6 s is 0:16 long, as the player says.
        assert_eq!(part_in_seconds(0, tenths(156)), [16, 0, 16]);
        for (from, until) in [(54, 156), (55, 156), (3, 7), (10, 10), (0, 4)] {
            let [long, a, b] = part_in_seconds(tenths(from), tenths(until));
            assert_eq!(long, b - a, "{from} to {until}");
        }
    }
}
