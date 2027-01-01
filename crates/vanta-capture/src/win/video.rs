//! The video side: what is captured (a window or a screen, see [`wgc`]),
//! made into what an encoder takes ([`super::convert`]) and encoded
//! ([`super::encoder`]). Pictures never leave the graphics card until they
//! are encoded, unless it has no encoder.

use super::convert::{is_light, Converter};
use super::door::{Door, With};
use super::duplication::Duplication;
pub use super::encoder::Packet;
use super::encoder::{Encoder, Plan};
use super::over::{Drawer, Where};
use super::shots::Shot;
use super::still::{Print, Still};
use super::wgc::{Compositor, Target, Wish};
use super::{clock, fail, screens, Bell};
use crate::codec::{output_size, Codec, Video, FPS};
use crate::light::Light;
use crate::mp4::Colour;
use crate::over::Over;
use crate::pace::{least_between, Pace};
use crate::source::{fit, way, Area, Source, Way};
use crate::turns::Unruly;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::Result;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;

/// What the video side is asked to do.
pub struct VideoOptions {
    pub source: Source,
    pub video: Video,
    /// The mouse pointer in the video.
    pub cursor: bool,
    /// The games whose pictures are taken from inside them, by their
    /// programs.
    pub enter: Vec<String>,
}

/// A request from the main thread, served between frames.
pub enum VideoRequest {
    /// The current picture; `light`: with an HDR screen's own light.
    Screenshot { to: Sender<Shot>, light: bool },
    /// The next frame is a key frame (a recording starts on it).
    KeyFrame,
    /// Capture this from now on, in the same video: a picture of another
    /// size is fitted into it.
    Source(Source),
    /// This is drawn over the pictures from now on.
    Over(Over),
    /// Stop capturing and encoding and keep what there is (the game is no
    /// longer in front).
    Pause,
    /// Carry on after a pause, from a key frame.
    Resume,
    /// Nothing to do: wakes a sleeping video side so it sees `stop`.
    Wake,
}

/// Sends requests, and wakes the video side for them.
#[derive(Clone)]
pub struct Requests {
    to: Sender<VideoRequest>,
    bell: Arc<Bell>,
}

impl Requests {
    /// False when the video side has ended.
    pub fn send(&self, r: VideoRequest) -> bool {
        let ok = self.to.send(r).is_ok();
        self.bell.ring();
        ok
    }
}

/// The video side's end of [`Requests`].
pub struct Inbox {
    from: Receiver<VideoRequest>,
    bell: Arc<Bell>,
}

pub fn requests() -> Result<(Requests, Inbox)> {
    let (to, from) = std::sync::mpsc::channel();
    let bell = Arc::new(Bell::new()?);
    Ok((
        Requests {
            to,
            bell: Arc::clone(&bell),
        },
        Inbox { from, bell },
    ))
}

/// With nothing changing on the screen a frame is still encoded this often,
/// so a clip saved then ends where it was asked.
const STILL: i64 = 10_000_000;

/// Looks at the older way's pictures this often while nothing changes: it
/// has no bell.
const GLANCE_MS: i64 = 250;

/// Looks this often whether the screen is in HDR now, or another one.
const FOLLOW: Duration = Duration::from_secs(1);

/// The longest sleep when only a bell can end it.
const LONG: Duration = Duration::from_secs(60);

/// How a picture is obtained.
enum Eye {
    Compositor(Compositor),
    Duplication(Duplication),
}

/// What is captured, on the graphics card its screen is on.
struct Camera {
    device: ID3D11Device,
    ctx: ID3D11DeviceContext,
    bell: Arc<Bell>,
    cursor: bool,
    fps: u32,
    eye: Eye,
    /// The other way, beside it.
    door: Door,
    enter: Vec<String>,
    source: Source,
    screen: screens::Screen,
    /// The screen's light, when it is in HDR and handed over as it is.
    hdr: Option<screens::Hdr>,
    followed: Instant,
    /// The older way is not told that its screen is gone.
    unplugged: bool,
    /// The window captured, if it is one.
    window: Option<isize>,
    /// The part of the picture asked for, of a screen.
    part: Option<Area>,
    /// The size of what is captured, as first seen.
    size: (u32, u32),
    /// A screen's pictures are compared: programs draw again what was there.
    still: Option<Still>,
    /// The last encoded picture's numbers.
    print: Option<Print>,
}

fn screen_of(source: &Source) -> Result<screens::Screen> {
    match source {
        Source::Window { handle, .. } => screens::of_window(*handle),
        Source::Screen(name) => screens::named(name),
        Source::Part { screen, .. } => screens::named(screen),
    }
}

impl Camera {
    fn open(source: &Source, cursor: bool, fps: u32, bell: &Arc<Bell>) -> Result<Self> {
        let screen = screen_of(source)?;
        let (device, ctx) = screen.device()?;
        Self::on(device, ctx, screen, source, cursor, fps, bell)
    }

    /// Goes into these games for their pictures.
    fn entering(mut self, games: &[String]) -> Self {
        self.enter = games.to_vec();
        self.door = Door::to(games, &self.source, self.hdr.is_some());
        self.knock();
        self
    }

    /// Goes in, where there is a game to and it is time to try.
    fn knock(&mut self) {
        self.door.try_it(With {
            device: &self.device,
            ctx: &self.ctx,
            bell: &self.bell,
            least: least_between(self.fps),
        });
    }

    fn on(
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        screen: screens::Screen,
        source: &Source,
        cursor: bool,
        fps: u32,
        bell: &Arc<Bell>,
    ) -> Result<Self> {
        let mut hdr = screen.hdr();
        let wish = Wish {
            cursor,
            least: least_between(fps),
            light: hdr.is_some(),
        };
        let abilities = super::wgc::abilities();
        let fills = match source {
            Source::Window { handle, .. } => screens::fills(*handle, &screen),
            _ => true,
        };
        // With a border rather than lying on its side.
        let compositor = abilities.no_border || screen.is_turned();
        let eye = match way(source, abilities.works, compositor, fills) {
            Way::Window => {
                let Source::Window { handle, inside } = *source else {
                    return Err(fail("no window to capture"));
                };
                let target = Target::Window { handle, inside };
                let eye = match Compositor::open(&device, target, wish, bell) {
                    // Windows does not hand this one over: the screen it
                    // fills is the same picture.
                    Err(_) if fills => {
                        let target = Target::Screen(screen.monitor);
                        Compositor::open(&device, target, wish, bell)
                    }
                    opened => opened,
                };
                Eye::Compositor(eye?)
            }
            Way::Screen => Eye::Compositor(Compositor::open(
                &device,
                Target::Screen(screen.monitor),
                wish,
                bell,
            )?),
            Way::OldScreen => {
                // Windows makes an ordinary picture of it itself.
                hdr = None;
                Eye::Duplication(Duplication::open(
                    &device,
                    &ctx,
                    screen.output.clone(),
                    (screen.rect.left, screen.rect.top),
                    cursor,
                )?)
            }
        };
        let whole = screen.size();
        let (part, size) = match source {
            Source::Part { area, .. } => {
                let area = area.within(whole.0, whole.1);
                (Some(area), (area.w, area.h))
            }
            // A game is recorded at its screen's size, so that one in a
            // window and one that fills the screen give the same video.
            Source::Screen(_) | Source::Window { inside: true, .. } => (None, whole),
            Source::Window { handle, .. } => (None, screens::window_size(*handle).unwrap_or(whole)),
        };
        // A game draws a new picture each time; a screen is often still.
        let still = match source {
            Source::Window { .. } => None,
            _ => Some(Still::new(&device, &ctx)?),
        };
        Ok(Self {
            device,
            ctx,
            bell: Arc::clone(bell),
            cursor,
            fps,
            eye,
            door: Door::default(),
            enter: Vec::new(),
            source: source.clone(),
            screen,
            hdr,
            followed: Instant::now(),
            unplugged: false,
            window: match source {
                Source::Window { handle, .. } => Some(*handle),
                _ => None,
            },
            part,
            size,
            still,
            print: None,
        })
    }

    /// Captures something else from now on, with the same device: what is
    /// encoded stays one video.
    fn turn_to(&mut self, source: &Source) -> Result<()> {
        let screen = screen_of(source)?;
        let enter = std::mem::take(&mut self.enter);
        let new = Self::on(
            self.device.clone(),
            self.ctx.clone(),
            screen,
            source,
            self.cursor,
            self.fps,
            &self.bell,
        );
        let new = match new {
            Ok(new) => new,
            Err(e) => {
                self.enter = enter;
                return Err(e);
            }
        };
        // First out of the one, then into the other.
        *self = new;
        self.door = Door::to(&enter, source, self.hdr.is_some());
        self.enter = enter;
        self.knock();
        Ok(())
    }

    /// The light its pictures are in.
    fn light(&self) -> Light {
        self.hdr.map_or(Light::PLAIN, |h| h.light)
    }

    /// Goes along with the window to another screen, and with the screen
    /// into HDR and out of it. True when pictures come anew.
    fn follow(&mut self) -> Result<bool> {
        if self.followed.elapsed() < FOLLOW {
            return Ok(false);
        }
        self.followed = Instant::now();
        if let Eye::Duplication(d) = &self.eye {
            self.unplugged = d.is_lost() && !self.screen.is_there();
            return Ok(false);
        }
        self.knock();
        let moved = self
            .window
            .filter(|h| screens::is_there(*h))
            .is_some_and(|h| screens::monitor_of(h) != self.screen.monitor);
        if !moved && self.screen.is_current() {
            return Ok(false);
        }
        let Ok(screen) = screen_of(&self.source) else {
            // Between two states: the next look finds out.
            return Ok(false);
        };
        let hdr = screen.hdr();
        if hdr.is_some() != self.hdr.is_some() {
            // Pictures of the other kind from here on.
            let source = self.source.clone();
            // Not to be had while the screen changes: the old one goes on,
            // and the next look tries again.
            return Ok(self.turn_to(&source).is_ok());
        }
        self.hdr = hdr;
        self.screen = screen;
        Ok(false)
    }

    /// The newest picture, if one came since the last look: when it was
    /// drawn.
    fn look(&mut self) -> Result<Option<i64>> {
        let was = self.door.is_open();
        let from_inside = self.door.look();
        let is = self.door.is_open();
        if is != was {
            // One way at a time; the other is there when it is needed.
            match &mut self.eye {
                Eye::Compositor(c) if is => c.stop(),
                Eye::Compositor(c) => c.start()?,
                Eye::Duplication(d) if is => d.stop(),
                Eye::Duplication(d) => {
                    // As in `start`.
                    let _ = d.start();
                }
            }
        }
        if is {
            return Ok(from_inside);
        }
        let new = match &mut self.eye {
            Eye::Compositor(c) => c.look()?,
            Eye::Duplication(d) => d.look(0)?,
        };
        if new.is_some() {
            self.door.forget();
        }
        Ok(new)
    }

    /// Pictures come from inside the game now.
    fn is_inside(&self) -> bool {
        self.door.is_open()
    }

    /// Sleeps until something may have come, at most this long (100 ns).
    /// The older way has a new picture at the end of it, if one came.
    fn wait(&mut self, time: i64) -> Result<Option<i64>> {
        if time <= 0 {
            return Ok(None);
        }
        if self.door.is_open() {
            self.sleep(time);
            return Ok(None);
        }
        match &mut self.eye {
            Eye::Compositor(_) => {
                self.sleep(time);
                Ok(None)
            }
            Eye::Duplication(d) => d.look((time / 10_000).clamp(1, GLANCE_MS) as u32),
        }
    }

    fn sleep(&self, time: i64) {
        if time > 0 {
            self.bell.wait(Duration::from_nanos(time as u64 * 100));
        }
    }

    /// The older way makes a copy at each look: it looks once a frame, and
    /// sleeps until then.
    fn rest(&self, until: i64) {
        if matches!(self.eye, Eye::Duplication(_)) && !self.door.is_open() {
            self.sleep(until - clock::now());
        }
    }

    fn start(&mut self) -> Result<()> {
        self.door.start();
        if self.door.is_open() {
            return Ok(());
        }
        match &mut self.eye {
            Eye::Compositor(c) => c.start(),
            Eye::Duplication(d) => {
                // Refused for a moment (a UAC prompt, a mode change): each
                // look tries again.
                let _ = d.start();
                Ok(())
            }
        }
    }

    fn stop(&mut self) {
        self.door.stop();
        match &mut self.eye {
            Eye::Compositor(c) => c.stop(),
            Eye::Duplication(d) => d.stop(),
        }
    }

    fn gone(&self) -> bool {
        let closed = matches!(&self.eye, Eye::Compositor(c) if c.gone());
        // Windows' word can come late, or not at all for a window that was
        // gone before it was asked for.
        closed || self.unplugged || self.window.is_some_and(|h| !screens::is_there(h))
    }

    /// The newest picture, and which part of the texture it is.
    fn picture(&self) -> Option<(&ID3D11Texture2D, Area)> {
        let seen = match &self.eye {
            _ if self.door.is_open() => None,
            Eye::Compositor(c) => c.picture(),
            Eye::Duplication(d) => d.picture(),
        };
        let (texture, whole) = seen.or_else(|| self.door.picture())?;
        let area = self.part.map_or(whole, |p| p.within(whole.w, whole.h));
        Some((texture, area))
    }

    /// Which part of the desktop it is, of a screen.
    fn desktop(&self) -> Option<Area> {
        if self.window.is_some() {
            return None;
        }
        let part = self.part.unwrap_or(Area::whole(self.size.0, self.size.1));
        let corner = &self.screen.rect;
        Some(Area::new(
            corner.left + part.x,
            corner.top + part.y,
            part.w,
            part.h,
        ))
    }

    /// Whether the newest picture is the one encoded last, drawn again.
    /// When the graphics card is too busy to say, it is not.
    fn same_as_last(&mut self) -> bool {
        let patience = Duration::from_nanos(500_000_000 / u64::from(self.fps));
        let print = match (&self.still, self.picture()) {
            (Some(s), Some((t, a))) => s.print(t, a, patience).ok().flatten(),
            _ => None,
        };
        let same = print.is_some() && print == self.print;
        self.print = print;
        same
    }

    /// The newest picture, out of the graphics card.
    fn shot(&self, conv: &mut Converter, light: bool) -> Result<Shot> {
        let (texture, area) = self.picture().ok_or_else(|| fail("no picture"))?;
        let light = if light && is_light(texture) {
            let half = (DXGI_FORMAT_R16G16B16A16_FLOAT, 8);
            let rows = super::rows_of(&self.device, &self.ctx, texture, area, half)?;
            Some(rows)
        } else {
            None
        };
        let (texture, area) = conv.plain(texture, area, &self.light())?;
        let (width, height, bgra) = super::read_back(&self.device, &self.ctx, &texture, area)?;
        Ok(Shot {
            width,
            height,
            bgra,
            light,
        })
    }
}

/// How the video is made, once started.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Made {
    pub size: (u32, u32),
    /// Frames a second.
    pub fps: u32,
    /// About what it takes, bits a second.
    pub about: u32,
    /// Another codec than the one asked for where the card has none for it.
    pub codec: Codec,
    pub colour: Colour,
    /// The card has no encoder: the processor does it.
    pub software: bool,
}

/// What the video side says while it runs.
pub enum VideoNews {
    /// It has started.
    Ready(Made),
    /// The window captured was closed, or this one cannot be: the last
    /// picture stays until another source is given.
    SourceGone(Source),
    /// This of what is to be drawn over it cannot be had. The text says why.
    NotOver(String),
    /// Pictures come from inside the game now, or no longer.
    Inside(bool),
    /// The encoder did this, which it was told not to: another one took over.
    TookOver(Unruly),
    /// The graphics card it runs on.
    Card(String),
}

/// The camera, and the encoder for its pictures: the graphics card's if it
/// may be (`card`) and there is one.
fn set_up(
    opts: &VideoOptions,
    bell: &Arc<Bell>,
    card: bool,
) -> Result<(Camera, Converter, Encoder, u32)> {
    let fps = |video: &Video| -> Result<u32> {
        let fps = match video.fps {
            0 => screen_of(&opts.source)?.refresh(),
            n => n,
        };
        Ok(fps.clamp(FPS.0, FPS.1))
    };
    let plan = |video: Video, camera: &Camera| Plan {
        video,
        size: output_size(camera.size.0, camera.size.1, video.max_height),
        fps: camera.fps,
        after: None,
    };
    let rate = fps(&opts.video)?;
    let camera = Camera::open(&opts.source, opts.cursor, rate, bell)?;
    let ready = |camera: Camera, conv, encoder| (camera.entering(&opts.enter), conv, encoder, rate);
    // HDR where the screen is in it now and everything there can do it.
    for hdr in [true, false] {
        if !card || hdr && !(opts.video.hdr && camera.hdr.is_some()) {
            continue;
        }
        let plan = plan(Video { hdr, ..opts.video }, &camera);
        let (d, c) = (&camera.device, &camera.ctx);
        let Ok(encoder) = Encoder::on_the_card(d, c, &plan, bell) else {
            continue;
        };
        match Converter::new(d, c, plan.size, plan.fps, encoder.deep) {
            Ok(conv) => return Ok(ready(camera, conv, encoder)),
            Err(e) if !encoder.deep => return Err(e),
            Err(_) => {}
        }
    }
    // By the processor: fewer and smaller pictures.
    drop(camera);
    let video = opts.video.in_software();
    let rate = fps(&video)?;
    let camera = Camera::open(&opts.source, opts.cursor, rate, bell)?;
    let plan = plan(video, &camera);
    let (d, c) = (&camera.device, &camera.ctx);
    let encoder = Encoder::software(d, c, &plan, bell)?;
    let conv = Converter::new(d, c, plan.size, plan.fps, false)?;
    Ok((camera.entering(&opts.enter), conv, encoder, rate))
}

/// Another encoder takes over from one that does `what` it must not. True
/// when what it makes cannot go on in the same file.
fn take_over(
    (device, ctx): (&ID3D11Device, &ID3D11DeviceContext),
    conv: &mut Converter,
    encoder: &mut Encoder,
    bell: &Arc<Bell>,
    what: Unruly,
) -> Result<bool> {
    let new = encoder.instead(device, ctx, bell, what)?;
    let is = |e: &Encoder| (e.codec, e.deep, e.is_software());
    let other = is(&new) != is(encoder) || what == Unruly::Order;
    if new.deep != encoder.deep {
        let size = conv.size();
        *conv = Converter::new(device, ctx, size, encoder.fps(), new.deep)?;
    }
    *encoder = new;
    Ok(other)
}

/// Runs the video side until `stop`: frames go to `sink`, requests are
/// served between frames, `news` hears of the rest.
pub fn run(
    opts: &VideoOptions,
    stop: &AtomicBool,
    inbox: &Inbox,
    mut news: impl FnMut(VideoNews),
    mut sink: impl FnMut(Packet),
) -> Result<()> {
    let (mut camera, mut conv, mut encoder, fps) = set_up(opts, &inbox.bell, true)?;
    let (w, h) = conv.size();
    let nothing = crate::mp4::Light::NONE;
    let made = |encoder: &Encoder, camera: &Camera| {
        VideoNews::Ready(Made {
            size: (w, h),
            fps,
            about: encoder.about,
            codec: encoder.codec,
            colour: encoder.colour(camera.hdr.map_or(nothing, |h| h.made)),
            software: encoder.is_software(),
        })
    };
    if let Some(card) = camera.screen.card() {
        news(VideoNews::Card(card));
    }
    news(made(&encoder, &camera));

    let period = 10_000_000 / i64::from(fps);
    let mut state = Turn::new(fps, opts.video.key_secs);
    while !stop.load(Ordering::Relaxed) {
        encoder.hand(&mut sink)?;
        if let Some(what) = encoder.unruly(clock::now()) {
            let card = (&camera.device, &camera.ctx);
            if take_over(card, &mut conv, &mut encoder, &inbox.bell, what)? {
                // What there is of the one before is no part of this video.
                news(made(&encoder, &camera));
            }
            news(VideoNews::TookOver(what));
            state.key = true;
            continue;
        }
        if !encoder.wants()? {
            // Its bell rings when it does.
            inbox.bell.wait(LONG);
            continue;
        }
        // The encoder waits for this frame for as long as it takes: through
        // a pause, and while nothing on the screen changes. What it made of
        // the ones before is handed over meanwhile.
        let mut meanwhile = || encoder.hand(&mut sink);
        let next = state.next(
            &mut camera,
            &mut conv,
            inbox,
            stop,
            &mut news,
            &mut meanwhile,
        )?;
        let Some(place) = next else {
            break;
        };
        let (time, key) = state.take(place);
        let (texture, shown) = {
            let Some((picture, area)) = camera.picture() else {
                return Err(fail("no picture to encode"));
            };
            let to = fit(area.w, area.h, w, h);
            (conv.convert(picture, area, to, &camera.light())?, to)
        };
        if let Some(over) = &mut state.over {
            let light = camera.light();
            let at = Where {
                desktop: camera.desktop(),
                shown,
            };
            // The video is worth more than what is over it.
            let deep = encoder.deep.then_some(&light);
            if let Err(e) = over.draw(&texture, deep, at, clock::now()) {
                state.over = None;
                news(VideoNews::NotOver(e.to_string()));
            }
        }
        encoder.input(&texture, (time, period), key)?;
    }
    Ok(())
}

/// Between two frames.
struct Turn {
    pace: Pace,
    /// When the newest picture not encoded yet was drawn.
    fresh: Option<i64>,
    /// The next frame is a key frame.
    key: bool,
    /// When the last one was, and how long after it another must be. The
    /// encoder counts frames, and there are few of them while nothing moves.
    keyed: Option<i64>,
    key_every: i64,
    paused: bool,
    told_gone: bool,
    told_inside: bool,
    /// What is drawn over the pictures.
    over: Option<Drawer>,
}

impl Turn {
    fn new(fps: u32, key_secs: u32) -> Self {
        Self {
            pace: Pace::new(fps, clock::now()),
            fresh: None,
            key: false,
            keyed: None,
            key_every: i64::from(key_secs) * 10_000_000,
            paused: false,
            told_gone: false,
            told_inside: false,
            over: None,
        }
    }

    /// Takes a place: its time, and whether it is a key frame.
    fn take(&mut self, place: i64) -> (i64, bool) {
        let time = self.pace.take(place);
        let due = self.keyed.is_none_or(|k| time - k >= self.key_every);
        let key = std::mem::take(&mut self.key) || due;
        if key {
            self.keyed = Some(time);
        }
        (time, key)
    }

    /// Waits for the next frame and says its place; `None` to end. Does
    /// `meanwhile` each time it wakes.
    fn next(
        &mut self,
        camera: &mut Camera,
        conv: &mut Converter,
        inbox: &Inbox,
        stop: &AtomicBool,
        news: &mut impl FnMut(VideoNews),
        meanwhile: &mut impl FnMut() -> Result<()>,
    ) -> Result<Option<i64>> {
        loop {
            meanwhile()?;
            if !self.serve(camera, conv, inbox, stop, news, meanwhile)? {
                return Ok(None);
            }
            if camera.follow()? {
                conv.forget();
                self.fresh = None;
            }
            camera.rest(self.pace.next());
            if let Some(at) = camera.look()? {
                self.fresh = Some(clock::of(at));
            }
            if camera.is_inside() != self.told_inside {
                self.told_inside = camera.is_inside();
                news(VideoNews::Inside(self.told_inside));
            }
            if camera.gone() && !std::mem::replace(&mut self.told_gone, true) {
                news(VideoNews::SourceGone(camera.source.clone()));
            }
            let now = clock::now();
            if let Some(why) = self.over.as_mut().and_then(Drawer::failed) {
                news(VideoNews::NotOver(why));
            }
            let new_over = self.over.as_ref().is_some_and(|o| o.changed(now));
            let due = if let Some(at) = self.fresh {
                let place = self.pace.place(at);
                // Too soon after the last one: its turn is the next place,
                // unless a newer one comes first.
                let place =
                    place.or_else(|| (now >= self.pace.next()).then(|| self.pace.after_last()));
                if let Some(place) = place {
                    self.fresh = None;
                    // Asked for a key frame too: the next picture is
                    // compared with this one.
                    let same = camera.same_as_last();
                    if self.key || !same || new_over {
                        return Ok(Some(place));
                    }
                    continue;
                }
                self.pace.next()
            } else if camera.picture().is_none() {
                // Nothing came yet: a window made small has no picture.
                now + STILL
            } else {
                // Nothing new: a frame now and then all the same, and one
                // at once when a recording starts on it.
                let due = match self.pace.last() {
                    Some(last) if !self.key && !new_over => {
                        let turns = self.over.as_ref().and_then(|o| o.turns(now));
                        (last + STILL).min(turns.unwrap_or(i64::MAX).max(self.pace.next()))
                    }
                    _ => self.pace.next(),
                };
                if now >= due {
                    return Ok(Some(self.pace.place(now).unwrap_or(self.pace.after_last())));
                }
                due
            };
            if let Some(at) = camera.wait(due - now)? {
                self.fresh = Some(clock::of(at));
            }
        }
    }

    /// Does what was asked for since the last frame; while paused, waits
    /// for it. False to end.
    fn serve(
        &mut self,
        camera: &mut Camera,
        conv: &mut Converter,
        inbox: &Inbox,
        stop: &AtomicBool,
        news: &mut impl FnMut(VideoNews),
        meanwhile: &mut impl FnMut() -> Result<()>,
    ) -> Result<bool> {
        loop {
            if stop.load(Ordering::Relaxed) {
                return Ok(false);
            }
            match inbox.from.try_recv() {
                Err(TryRecvError::Empty) if self.paused => {
                    // Only a request, or the last frames, can come.
                    meanwhile()?;
                    inbox.bell.wait(LONG);
                }
                Err(TryRecvError::Empty) => return Ok(true),
                Err(TryRecvError::Disconnected) => return Ok(false),
                Ok(VideoRequest::Screenshot { to, light }) => {
                    if self.paused {
                        // What is captured is not being read: one look.
                        look_once(camera)?;
                    }
                    if let Ok(shot) = camera.shot(conv, light) {
                        let _ = to.send(shot);
                    }
                    if self.paused {
                        camera.stop();
                        conv.forget();
                    }
                }
                Ok(VideoRequest::KeyFrame) => self.key = true,
                Ok(VideoRequest::Source(source)) => {
                    // Where the new one cannot be had, the old one stays.
                    if camera.turn_to(&source).is_ok() {
                        conv.forget();
                        self.fresh = None;
                        self.told_gone = false;
                        if self.paused {
                            camera.stop();
                        }
                    } else {
                        news(VideoNews::SourceGone(source));
                    }
                }
                Ok(VideoRequest::Over(over)) => {
                    if over.is_empty() {
                        self.over = None;
                    } else if let Some(drawer) = &mut self.over {
                        drawer.turn_to(&over, &inbox.bell);
                    } else {
                        let (d, c) = (&camera.device, &camera.ctx);
                        match Drawer::new(d, c, &inbox.bell, &over) {
                            Ok(drawer) => self.over = Some(drawer),
                            Err(e) => news(VideoNews::NotOver(e.to_string())),
                        }
                    }
                }
                Ok(VideoRequest::Pause) => {
                    if !self.paused {
                        self.paused = true;
                        clock::pause();
                        // Windows stops keeping pictures for us: one that
                        // waited for its place is gone too.
                        camera.stop();
                        conv.forget();
                        self.fresh = None;
                    }
                }
                Ok(VideoRequest::Resume) => {
                    if self.paused {
                        self.paused = false;
                        clock::resume();
                        camera.start()?;
                        self.key = true;
                    }
                }
                Ok(VideoRequest::Wake) => {}
            }
        }
    }
}

/// One picture of `source`, with nothing recorded; `light`: with an HDR
/// screen's own.
pub fn one(source: &Source, cursor: bool, light: bool) -> Result<Shot> {
    let bell = Arc::new(Bell::new()?);
    let mut camera = Camera::open(source, cursor, FPS.1, &bell)?;
    first_look(&mut camera)?;
    let mut conv = Converter::for_no_video(&camera.device, &camera.ctx);
    camera.shot(&mut conv, light)
}

/// Starts a camera that is stopped and waits for its first picture, a
/// moment at most.
fn look_once(camera: &mut Camera) -> Result<()> {
    camera.start()?;
    first_look(camera)
}

fn first_look(camera: &mut Camera) -> Result<()> {
    let until = Instant::now() + Duration::from_millis(500);
    while camera.look()?.is_none() && Instant::now() < until {
        camera.sleep(200_000);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
