//! What is playing, from Windows' media sessions
//! (`GlobalSystemMediaTransportControlsSessionManager`): the current track,
//! the players and which one is shown, its artwork, its timeline (the
//! position moved on locally between reads), seeking, and the previous,
//! play/pause and next buttons. For the island's "Now playing" page.
//!
//! The sessions are read on a thread of their own, in the multithreaded
//! apartment. Windows' events only mark what changed and wake that thread,
//! so a burst of them is read once, and a player that does not answer is
//! given up on after a few seconds. The `wake` given to [`Watch::start`]
//! runs after each change of the [`Watch::snapshot`].
//!
//! Ported from Muelle 0.1.34 (`apps/dock/src/media.rs`, MIT), with its
//! tests. Changed here: the caller is woken by a callback, not a window
//! message; the artwork is left square (the app rounds it when it draws
//! it); a track with no artwork has none (Muelle's bundled picture is not
//! taken).

// `allow(unsafe_code)`: the media thread enters and leaves its WinRT
// apartment through Win32 calls with no safe wrapper.
#![allow(unsafe_code)]

use std::{
    cell::Cell,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use windows::{
    core::RuntimeType,
    Foundation::TypedEventHandler,
    Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Storage::Streams::{DataReader, IRandomAccessStreamReference},
    Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
};
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

use crate::{icons::IconImage, imagery, names};

mod selection;
use selection::{Candidate, Selection};

const SESSION: u8 = 1;
const TRACK: u8 = 2;
const PLAYBACK: u8 = 4;
const TIMELINE: u8 = 8;
const TIMEOUT: Duration = Duration::from_secs(3);

/// The artwork's longest edge, pixels: sharp at 62 DIPs on a screen at
/// 300 %, and the largest file read for it (a browser hands over every
/// cover as a PNG).
const ARTWORK: u32 = 256;
const ARTWORK_BYTES: u64 = 8 * 1024 * 1024;

/// A player says where it went after a seek a moment later: until then, and
/// no longer than this, the place asked for holds.
const SEEK_HOLDS: Duration = Duration::from_millis(1500);

/// So near to it, the player is where it was asked to go.
const SEEK_NEAR: Duration = Duration::from_secs(2);

/// A local monotonic anchor, advanced without querying the player on each tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timeline {
    position: Duration,
    /// The track's length.
    pub duration: Duration,
    recorded: Instant,
    rate: f64,
    seek: Option<SeekRange>,
}

/// The track's range and the part of it the player lets one seek to, in
/// Windows' 100-nanosecond ticks.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SeekRange {
    start: i64,
    end: i64,
    minimum: i64,
    maximum: i64,
}

impl SeekRange {
    fn new(start: i64, end: i64, minimum: i64, maximum: i64) -> Option<Self> {
        end.checked_sub(start).filter(|length| *length > 0)?;
        let (minimum, maximum) = (minimum.max(start), maximum.min(end));
        (minimum < maximum).then_some(Self {
            start,
            end,
            minimum,
            maximum,
        })
    }

    fn position(self, fraction: f64) -> Option<i64> {
        if !fraction.is_finite() {
            return None;
        }
        let offset = ((self.end - self.start) as f64 * fraction.clamp(0.0, 1.0)).round() as i64;
        Some(
            self.start
                .saturating_add(offset)
                .clamp(self.minimum, self.maximum),
        )
    }
}

impl Timeline {
    fn new(start: i64, end: i64, position: i64, age: Duration, rate: f64) -> Option<Self> {
        let length = end.checked_sub(start).filter(|length| *length > 0)?;
        let duration = Duration::from_secs_f64(length as f64 / 10_000_000.0);
        let relative = position.clamp(start, end).checked_sub(start)?;
        let rate = if rate.is_finite() { rate } else { 1.0 };
        let seconds = (relative as f64 / 10_000_000.0 + age.as_secs_f64() * rate)
            .clamp(0.0, duration.as_secs_f64());
        Some(Self {
            position: Duration::from_secs_f64(seconds),
            duration,
            recorded: Instant::now(),
            rate,
            seek: None,
        })
    }

    /// The position at `now`, from the last read and the playback rate.
    #[must_use]
    pub fn position_at(self, now: Instant) -> Duration {
        Duration::from_secs_f64(
            (self.position.as_secs_f64()
                + now.saturating_duration_since(self.recorded).as_secs_f64() * self.rate)
                .clamp(0.0, self.duration.as_secs_f64()),
        )
    }

    /// Whether the position still moves at `now`: playing, and not at an end.
    #[must_use]
    pub fn advancing(self, now: Instant) -> bool {
        let position = self.position_at(now);
        (self.rate > 0.0 && position < self.duration) || (self.rate < 0.0 && !position.is_zero())
    }

    /// Whether the player lets one seek in this track.
    #[must_use]
    pub fn seekable(self) -> bool {
        self.seek.is_some()
    }

    /// Whether both have the same length and the same seekable part.
    #[must_use]
    pub fn same_range(self, other: Self) -> bool {
        self.duration == other.duration && self.seek == other.seek
    }

    /// This timeline `since` a seek to `target`: the player may still say
    /// where it was before it, and the thumb would jump back there.
    fn after_seek(mut self, target: Duration, since: Duration) -> Self {
        let now = target
            .saturating_add(since.mul_f64(self.rate.max(0.0)))
            .min(self.duration);
        if since < SEEK_HOLDS && self.position.abs_diff(now) > SEEK_NEAR {
            self.position = now;
        }
        self
    }

    /// Local drag feedback only; the authoritative player snapshot replaces it.
    #[must_use]
    pub fn preview(mut self, fraction: f64) -> Self {
        if let Some(position) = self.seek.and_then(|range| range.position(fraction)) {
            let start = self.seek.map_or(0, |range| range.start);
            self.position = Duration::from_secs_f64((position - start) as f64 / 10_000_000.0);
            self.recorded = Instant::now();
            self.rate = 0.0;
        }
        self
    }
}

/// How long ago the player last updated its timeline: `updated` is a UTC
/// time in 100-nanosecond ticks since 1601. Zero when it gave none or one
/// in the future.
fn timeline_age(updated: i64, now: SystemTime) -> Duration {
    const UNIX_OFFSET: u128 = 116_444_736_000_000_000;
    if updated <= 0 {
        return Duration::ZERO;
    }
    let ticks = now
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos() / 100 + UNIX_OFFSET)
        .unwrap_or(0)
        .saturating_sub(updated as u128);
    Duration::from_secs_f64(ticks as f64 / 10_000_000.0)
}

/// A player's button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Previous,
    PlayPause,
    Next,
}

/// The shown player's track, its buttons and the players to choose from.
#[derive(Clone, Default, PartialEq)]
pub struct Track {
    generation: u64,
    /// The shown player's [`Player::id`].
    pub player: u64,
    /// The players with a track open, in the order they appeared.
    pub players: Vec<Player>,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Whether the player takes previous, play/pause and next.
    pub previous: bool,
    pub toggle: bool,
    pub next: bool,
    /// The track's artwork, at most 256 pixels on its long edge, square
    /// corners.
    pub artwork: Option<Arc<IconImage>>,
    /// Only while [`Watch::show_progress`] is on, and when the player gives
    /// a finite one.
    pub timeline: Option<Timeline>,
    /// Whether the player says how long it is, also while its place is not
    /// followed.
    pub lasts: bool,
}

/// A second in Windows' 100 ns.
const SECOND: i64 = 10_000_000;

/// A media session: an app that tells Windows what it plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    /// This watch's own number for it, for [`Watch::select`].
    pub id: u64,
    /// The app's name.
    pub name: String,
    /// The app's icon, as the taskbar draws it, [`SOURCE_ICON`] pixels
    /// square; none when Windows has none for it.
    pub icon: Option<Arc<IconImage>>,
    pub playing: bool,
}

/// The size the players' icons are read at, pixels: sharp at 16 DIPs on
/// a screen at 300 %.
pub const SOURCE_ICON: u32 = 48;

impl Track {
    /// A made-up track of the player `player`, stopped `at` into `length`,
    /// for a preview: every control is offered, none does anything.
    #[must_use]
    pub fn sample(title: &str, artist: &str, player: &str, at: Duration, length: Duration) -> Self {
        let ticks = |d: Duration| i64::try_from(d.as_nanos() / 100).unwrap_or(i64::MAX);
        let end = ticks(length);
        Self {
            title: title.to_owned(),
            artist: artist.to_owned(),
            player: 1,
            players: vec![Player {
                id: 1,
                name: player.to_owned(),
                icon: None,
                playing: true,
            }],
            playing: true,
            previous: true,
            toggle: true,
            next: true,
            lasts: end >= SECOND,
            timeline: Timeline::new(0, end, ticks(at), Duration::ZERO, 0.0).map(|t| Timeline {
                seek: SeekRange::new(0, end, 0, end),
                ..t
            }),
            ..Self::default()
        }
    }

    /// Whether both are the same track of the same player.
    #[must_use]
    pub fn same_item(&self, other: &Self) -> bool {
        self.generation == other.generation && self.player == other.player
    }

    /// Whether the player lets one seek in this track.
    #[must_use]
    pub fn seekable(&self) -> bool {
        self.timeline.is_some_and(Timeline::seekable)
    }

    /// Whether a seek started on `self` still means the same place in `other`.
    #[must_use]
    pub fn same_seek_target(&self, other: &Self) -> bool {
        self.same_item(other)
            && self.seekable()
            && self
                .timeline
                .zip(other.timeline)
                .is_some_and(|(a, b)| a.same_range(b))
    }

    /// Whether both draw the same, but for the timeline's position.
    #[must_use]
    pub fn same_content(&self, other: &Self) -> bool {
        self.generation == other.generation
            && self.player == other.player
            && self.players == other.players
            && self.title == other.title
            && self.artist == other.artist
            && self.playing == other.playing
            && self.previous == other.previous
            && self.toggle == other.toggle
            && self.next == other.next
            && self.seekable() == other.seekable()
            && match (&self.artwork, &other.artwork) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }

    /// The player before (`-1`) or after (`1`) the shown one, wrapping;
    /// `None` with fewer than two.
    #[must_use]
    pub fn adjacent_player(&self, direction: i8) -> Option<u64> {
        let index = self
            .players
            .iter()
            .position(|player| player.id == self.player)?;
        let next = (index as isize + isize::from(direction)).rem_euclid(self.players.len() as isize)
            as usize;
        (self.players.len() > 1).then_some(self.players[next].id)
    }
}

#[cfg(test)]
impl Track {
    pub fn test_fixture() -> Self {
        Self {
            title: "A deliberately long track title for clipping".into(),
            artist: "Artist".into(),
            playing: true,
            previous: true,
            toggle: true,
            next: true,
            timeline: Timeline::new(0, 2_400_000_000, 420_000_000, Duration::ZERO, 1.0).map(
                |mut timeline| {
                    timeline.seek = SeekRange::new(0, 2_400_000_000, 0, 2_400_000_000);
                    timeline
                },
            ),
            ..Default::default()
        }
    }
}

/// The track's own artwork, if it has one.
#[must_use]
pub fn artwork(track: &Track) -> Option<&IconImage> {
    track.artwork.as_deref()
}

fn read_artwork(thumbnail: IRandomAccessStreamReference) -> Option<Arc<IconImage>> {
    let stream =
        complete_with_timeout(thumbnail.OpenReadAsync().ok()?, Duration::from_millis(400))?;
    let size = stream.Size().ok()?;
    // Reject oversized streams before allocating or asking Windows to decode.
    if size == 0 || size > ARTWORK_BYTES {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    if complete_with_timeout(
        reader.LoadAsync(size as u32).ok()?,
        Duration::from_millis(400),
    )? != size as u32
    {
        return None;
    }
    let mut bytes = vec![0; size as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    imagery::decode(&bytes, ARTWORK, 16_000_000).map(Arc::new)
}

#[derive(Clone)]
struct Events {
    wake: SyncSender<()>,
    dirty: Arc<AtomicU8>,
    order: Arc<AtomicU64>,
}

impl Events {
    fn mark(&self, flags: u8) {
        self.dirty.fetch_or(flags, Ordering::Release);
        let _ = self.wake.try_send(());
    }
}

/// The media sessions, read on their own thread (see the module). Dropping
/// it stops the thread.
pub struct Watch {
    alive: Arc<AtomicBool>,
    state: Arc<Mutex<Option<Track>>>,
    events: Events,
    commands: SyncSender<(u64, Control)>,
    seek: Arc<Mutex<SeekMailbox>>,
    progress: Arc<AtomicBool>,
    selection: Arc<Mutex<Option<(u64, u64)>>>,
}

#[derive(Clone, Copy)]
struct SeekRequest {
    generation: u64,
    fraction: f64,
    serial: u64,
}

#[derive(Default)]
struct SeekMailbox {
    pending: Option<SeekRequest>,
    serial: u64,
    completed: Option<(u64, bool)>,
}

struct Requests {
    buttons: Receiver<(u64, Control)>,
    seek: Arc<Mutex<SeekMailbox>>,
    selection: Arc<Mutex<Option<(u64, u64)>>>,
}

impl Watch {
    #[cfg(test)]
    pub fn test_snapshot(track: Track) -> Self {
        let (wake, _inbox) = mpsc::sync_channel(1);
        let (commands, _requests) = mpsc::sync_channel(4);
        Self {
            alive: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(Some(track))),
            events: Events {
                wake,
                dirty: Arc::new(AtomicU8::new(0)),
                order: Arc::new(AtomicU64::new(0)),
            },
            commands,
            seek: Arc::new(Mutex::new(SeekMailbox::default())),
            progress: Arc::new(AtomicBool::new(false)),
            selection: Arc::new(Mutex::new(None)),
        }
    }

    /// Starts reading the media sessions; `wake` runs on the media thread
    /// after each change of the [`snapshot`](Self::snapshot). `None` when
    /// the thread cannot start.
    pub fn start(wake: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let alive = Arc::new(AtomicBool::new(true));
        let state = Arc::new(Mutex::new(None));
        let progress = Arc::new(AtomicBool::new(false));
        let (sender, inbox) = mpsc::sync_channel(1);
        let (commands, requests) = mpsc::sync_channel(4);
        let seek = Arc::new(Mutex::new(SeekMailbox::default()));
        let selection = Arc::new(Mutex::new(None));
        let requests = Requests {
            buttons: requests,
            seek: seek.clone(),
            selection: selection.clone(),
        };
        let events = Events {
            wake: sender,
            dirty: Arc::new(AtomicU8::new(0)),
            order: Arc::new(AtomicU64::new(0)),
        };
        {
            let (alive, state, events) = (alive.clone(), state.clone(), events.clone());
            let progress = progress.clone();
            thread::Builder::new()
                .name("media".into())
                .spawn(move || {
                    // SAFETY: This is a new thread. The apartment is kept alive
                    // until all of the worker's WinRT objects have been dropped.
                    if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
                        run(&alive, &wake, &state, &events, &inbox, &requests, &progress);
                        // SAFETY: Balances the RoInitialize above; `run` has
                        // dropped every WinRT object it made.
                        unsafe { RoUninitialize() };
                    }
                })
                .ok()?;
        }
        Some(Self {
            alive,
            state,
            events,
            commands,
            seek,
            progress,
            selection,
        })
    }

    /// The shown player's track as last read; `None` when no player has a
    /// track open.
    #[must_use]
    pub fn snapshot(&self) -> Option<Track> {
        self.state.lock().ok().and_then(|state| state.clone())
    }

    /// Shows `player` (a [`Player::id`]) until another player starts
    /// playing. Sends it no playback command.
    pub fn select(&self, player: u64) {
        if let Ok(mut selection) = self.selection.lock() {
            *selection = Some((player, self.events.order.load(Ordering::Acquire)));
        }
        self.events.mark(0);
    }

    /// Subscribe only while the music popup is visible. Closing it also stops
    /// timeline reads, independently of the existing metadata/playback watch.
    pub fn show_progress(&self, visible: bool) {
        if self.progress.swap(visible, Ordering::AcqRel) != visible {
            self.events.mark(TIMELINE);
        }
    }

    /// Presses `control` on `track`'s player, if it still shows that track.
    /// Previous and next drop a seek not yet made.
    pub fn send(&self, track: &Track, control: Control) {
        if self.commands.try_send((track.generation, control)).is_ok() {
            if matches!(control, Control::Previous | Control::Next) {
                if let Ok(mut mailbox) = self.seek.lock() {
                    mailbox.pending = None;
                }
            }
            self.events.mark(0);
        }
    }

    /// Seeks `track` to `fraction` (0 to 1) of its length; the request's
    /// number for [`seek_result`](Self::seek_result). `None` when the track
    /// is not seekable or `fraction` is not finite.
    pub fn seek(&self, track: &Track, fraction: f64) -> Option<u64> {
        if !track.seekable() || !fraction.is_finite() {
            return None;
        }
        let serial = {
            let mut mailbox = self.seek.lock().ok()?;
            // One pending destination replaces older seeks while a player is
            // busy. No player API, artwork or allocation under this UI lock.
            mailbox.serial = mailbox.serial.wrapping_add(1);
            let serial = mailbox.serial;
            mailbox.pending = Some(SeekRequest {
                generation: track.generation,
                fraction: fraction.clamp(0.0, 1.0),
                serial,
            });
            serial
        };
        self.events.mark(0);
        Some(serial)
    }

    /// Whether the player took the seek numbered `serial` (or a later one);
    /// `None` while it has not answered.
    #[must_use]
    pub fn seek_result(&self, serial: u64) -> Option<bool> {
        self.seek
            .lock()
            .ok()
            .and_then(|mailbox| mailbox.completed)
            .filter(|(completed, _)| *completed >= serial)
            .map(|(_, accepted)| accepted)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // The worker can be inside a media app's asynchronous operation.
        self.alive.store(false, Ordering::Release);
        self.events.mark(0);
    }
}

fn complete<T: RuntimeType>(operation: IAsyncOperation<T>) -> Option<T> {
    complete_with_timeout(operation, TIMEOUT)
}

fn complete_with_timeout<T: RuntimeType>(
    operation: IAsyncOperation<T>,
    timeout: Duration,
) -> Option<T> {
    let (send, receive) = mpsc::channel();
    operation
        .SetCompleted(&AsyncOperationCompletedHandler::<T>::new(move |_, _| {
            // Only a wake-up crosses threads. Non-agile streams and all other
            // WinRT results are retrieved on the worker's original apartment.
            let _ = send.send(());
            Ok(())
        }))
        .ok()?;
    match receive.recv_timeout(timeout) {
        Ok(()) => operation.GetResults().ok(),
        Err(_) => {
            let _ = operation.Cancel();
            None
        }
    }
}

/// The name of the app behind a media session, from its `id` (an AppUserModelID
/// or a program's path). An ID that is not a path is looked up among the
/// apps Start lists, as Windows names them: a desktop app can set its own,
/// and Spotify's `Chromium.XMKCWABY7LM27PKOU3VC6KPQ5E` showed as "Chromium",
/// what was left of it after its last dot (Muelle's issue #130).
fn source_name(id: &str) -> String {
    if id.contains(['\\', '/', ':']) {
        return names::display_name(id);
    }
    names::shell_display_name(&format!("shell:AppsFolder\\{id}"))
        .unwrap_or_else(|| names::display_name(id))
}

/// The icon of the app `id` names (an app's user model id, or a
/// program's path).
fn source_icon(id: &str) -> Option<Arc<IconImage>> {
    let name = if id.contains(['\\', '/', ':']) {
        id.to_owned()
    } else {
        format!("shell:AppsFolder\\{id}")
    };
    crate::icons::load_icon_scaled(&name, SOURCE_ICON, false)
        .ok()
        .map(Arc::new)
}

/// What a player says of its track.
#[derive(Clone, Default)]
struct Item {
    title: String,
    artist: String,
    album: String,
    artwork: Option<Arc<IconImage>>,
}

impl Item {
    /// Takes what the player says now; whether it is another track. The
    /// same one said again (players do, when its picture comes late) stays
    /// the same: a drag or a seek under way is not dropped, a picture it
    /// has is not taken away, and an equal one is not drawn again.
    fn take(&mut self, mut new: Self) -> bool {
        let same = (&self.title, &self.artist, &self.album)
            == (&new.title, &new.artist, &new.album)
            && !self.title.is_empty();
        if same {
            let equal = match (&self.artwork, &new.artwork) {
                (Some(a), Some(b)) => a == b,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if equal {
                new.artwork = self.artwork.take();
            }
        }
        *self = new;
        !same
    }
}

/// A media session being watched.
struct Current {
    session: Session,
    choice: Candidate,
    name: String,
    icon: Option<Arc<IconImage>>,
    dirty: Arc<AtomicU8>,
    playback_order: Arc<AtomicU64>,
    track_event: Option<i64>,
    playback_event: Option<i64>,
    timeline_event: Option<i64>,
    item: Item,
    needs_track: bool,
    /// Whether it played when last looked at, and when it was seen to go
    /// on: some say no new place then, only the one before the pause.
    played: Option<bool>,
    resumed: Option<Instant>,
    /// The place of the last seek it took, and when.
    sought: Cell<Option<(Duration, Instant)>>,
}

impl Current {
    fn new(session: Session, id: u64, events: &Events) -> Self {
        let dirty = Arc::new(AtomicU8::new(TRACK | PLAYBACK));
        let playback_order = Arc::new(AtomicU64::new(0));
        let source = session
            .SourceAppUserModelId()
            .ok()
            .map(|id| id.to_string_lossy());
        let name = source.as_deref().map(source_name).unwrap_or_default();
        let icon = source.as_deref().and_then(source_icon);
        let track = events.clone();
        let playback = events.clone();
        let track_dirty = dirty.clone();
        let playback_dirty = dirty.clone();
        let order = playback_order.clone();
        let track_event = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                track_dirty.fetch_or(TRACK, Ordering::Release);
                track.mark(TRACK);
                Ok(())
            }))
            .ok();
        let playback_event = session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                order.fetch_max(
                    playback.order.fetch_add(1, Ordering::AcqRel) + 1,
                    Ordering::Release,
                );
                playback_dirty.fetch_or(PLAYBACK, Ordering::Release);
                playback.mark(PLAYBACK);
                Ok(())
            }))
            .ok();
        Self {
            session,
            choice: Candidate {
                id,
                ..Default::default()
            },
            name,
            icon,
            dirty,
            playback_order,
            track_event,
            playback_event,
            timeline_event: None,
            item: Item::default(),
            needs_track: true,
            played: None,
            resumed: None,
            sought: Cell::new(None),
        }
    }

    /// Reads the track; whether it is another one.
    fn update_track(&mut self) -> bool {
        // A failed read belongs to this metadata change, not to the previous
        // song. Never pair yesterday's title/artist with the current session.
        let mut new = Item::default();
        if let Some(properties) = self
            .session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(complete)
        {
            let text = |value: windows::core::Result<windows::core::HSTRING>| {
                value.map(|v| v.to_string_lossy()).unwrap_or_default()
            };
            new = Item {
                title: text(properties.Title()),
                artist: text(properties.Artist()),
                album: text(properties.AlbumTitle()),
                artwork: properties.Thumbnail().ok().and_then(read_artwork),
            };
        }
        let other = self.item.take(new);
        if other {
            self.sought.set(None);
        }
        other
    }

    /// It plays now, or not: when it goes on after a pause is remembered.
    fn plays(&mut self, playing: bool) {
        if playing && self.played == Some(false) {
            self.resumed = Some(Instant::now());
        }
        self.played = Some(playing);
    }

    fn watch_timeline(&mut self, enabled: bool, events: &Events) {
        if enabled && self.timeline_event.is_none() {
            let events = events.clone();
            self.timeline_event = self
                .session
                .TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
                    events.mark(TIMELINE);
                    Ok(())
                }))
                .ok();
        } else if !enabled {
            if let Some(token) = self.timeline_event.take() {
                let _ = self.session.RemoveTimelinePropertiesChanged(token);
            }
        }
    }

    fn snapshot(&self, generation: u64, progress: bool) -> Option<Track> {
        let info = self.session.GetPlaybackInfo().ok()?;
        let status = info.PlaybackStatus().ok()?;
        if !matches!(status, Status::Playing | Status::Paused | Status::Changing) {
            return None;
        }
        let playing = matches!(status, Status::Playing | Status::Changing);
        let controls = info.Controls().ok()?;
        let lasts = self.session.GetTimelineProperties().is_ok_and(|t| {
            let at = |t: windows::core::Result<windows::Foundation::TimeSpan>| {
                t.map(|t| t.Duration).unwrap_or_default()
            };
            at(t.EndTime()) - at(t.StartTime()) >= SECOND
        });
        let timeline = progress
            .then(|| {
                let timeline = self.session.GetTimelineProperties().ok()?;
                let rate = if playing {
                    info.PlaybackRate()
                        .ok()
                        .and_then(|rate| rate.Value().ok())
                        .unwrap_or(1.0)
                } else {
                    0.0
                };
                let mut result = Timeline::new(
                    timeline.StartTime().ok()?.Duration,
                    timeline.EndTime().ok()?.Duration,
                    timeline.Position().ok()?.Duration,
                    timeline
                        .LastUpdatedTime()
                        .map(|time| timeline_age(time.UniversalTime, SystemTime::now()))
                        .unwrap_or_default()
                        .min(self.resumed.map_or(Duration::MAX, |at| at.elapsed())),
                    rate,
                )?;
                if let Some((target, at)) = self.sought.get() {
                    result = result.after_seek(target, at.elapsed());
                }
                if status != Status::Changing
                    && controls.IsPlaybackPositionEnabled().unwrap_or(false)
                {
                    result.seek = SeekRange::new(
                        timeline.StartTime().ok()?.Duration,
                        timeline.EndTime().ok()?.Duration,
                        timeline.MinSeekTime().ok()?.Duration,
                        timeline.MaxSeekTime().ok()?.Duration,
                    );
                }
                Some(result)
            })
            .flatten();
        Some(Track {
            generation,
            player: self.choice.id,
            players: Vec::new(),
            title: self.item.title.clone(),
            artist: self.item.artist.clone(),
            artwork: self.item.artwork.clone(),
            playing,
            timeline,
            lasts,
            previous: controls.IsPreviousEnabled().unwrap_or(false),
            next: controls.IsNextEnabled().unwrap_or(false),
            toggle: controls.IsPlayPauseToggleEnabled().unwrap_or(false)
                || if playing {
                    controls.IsPauseEnabled()
                } else {
                    controls.IsPlayEnabled()
                }
                .unwrap_or(false),
        })
    }

    fn command(&self, control: Control) {
        let operation = match control {
            Control::Previous => self.session.TrySkipPreviousAsync(),
            Control::Next => self.session.TrySkipNextAsync(),
            Control::PlayPause => {
                let Ok(info) = self.session.GetPlaybackInfo() else {
                    return;
                };
                if info
                    .Controls()
                    .and_then(|c| c.IsPlayPauseToggleEnabled())
                    .unwrap_or(false)
                {
                    self.session.TryTogglePlayPauseAsync()
                } else if info
                    .PlaybackStatus()
                    .is_ok_and(|status| matches!(status, Status::Playing | Status::Changing))
                {
                    self.session.TryPauseAsync()
                } else {
                    self.session.TryPlayAsync()
                }
            }
        };
        if let Ok(operation) = operation {
            // Keep commands ordered even if the player acknowledges one slowly.
            let _ = complete(operation);
        }
    }

    fn seek(&self, fraction: f64) -> bool {
        // Revalidate capability and range on the media worker: both can change
        // during an advert or live stream without replacing the session.
        let position = (|| {
            let info = self.session.GetPlaybackInfo().ok()?;
            if info.PlaybackStatus().ok()? == Status::Changing {
                return None;
            }
            if !info.Controls().ok()?.IsPlaybackPositionEnabled().ok()? {
                return None;
            }
            let timeline = self.session.GetTimelineProperties().ok()?;
            let range = SeekRange::new(
                timeline.StartTime().ok()?.Duration,
                timeline.EndTime().ok()?.Duration,
                timeline.MinSeekTime().ok()?.Duration,
                timeline.MaxSeekTime().ok()?.Duration,
            )?;
            range.position(fraction).map(|to| (to, to - range.start))
        })();
        let Some((position, from_start)) = position else {
            return false;
        };
        let taken = self
            .session
            .TryChangePlaybackPositionAsync(position)
            .ok()
            .and_then(complete)
            .unwrap_or(false);
        if taken {
            let to = Duration::from_secs_f64(from_start.max(0) as f64 / 10_000_000.0);
            self.sought.set(Some((to, Instant::now())));
        }
        taken
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        if let Some(token) = self.track_event {
            let _ = self.session.RemoveMediaPropertiesChanged(token);
        }
        if let Some(token) = self.playback_event {
            let _ = self.session.RemovePlaybackInfoChanged(token);
        }
        if let Some(token) = self.timeline_event {
            let _ = self.session.RemoveTimelinePropertiesChanged(token);
        }
    }
}

fn session_is_live(manager: &Manager, session: &Session) -> bool {
    manager
        .GetSessions()
        .is_ok_and(|sessions| sessions.into_iter().any(|candidate| &candidate == session))
}

/// The media thread: reads what its events marked, until the [`Watch`] is
/// dropped.
fn run(
    alive: &AtomicBool,
    wake: &dyn Fn(),
    state: &Mutex<Option<Track>>,
    events: &Events,
    inbox: &Receiver<()>,
    requests: &Requests,
    progress: &AtomicBool,
) {
    let Some(manager) = Manager::RequestAsync().ok().and_then(complete) else {
        crate::log("media: Windows' media sessions did not answer");
        return;
    };
    let sessions = events.clone();
    let current_session = events.clone();
    let sessions_event = manager
        .SessionsChanged(&TypedEventHandler::new(move |_, _| {
            sessions.mark(SESSION);
            Ok(())
        }))
        .ok();
    let current_event = manager
        .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
            current_session.mark(SESSION);
            Ok(())
        }))
        .ok();
    let mut players: Vec<Current> = Vec::new();
    let mut selection = Selection::default();
    let mut next_id = 0;
    let mut initialized = false;
    let mut generation: u64 = 0;
    events.mark(SESSION);
    while inbox.recv().is_ok() && alive.load(Ordering::Acquire) {
        let dirty = events.dirty.swap(0, Ordering::AcqRel);
        if dirty & SESSION != 0 {
            if let Ok(sessions) = manager.GetSessions() {
                let sessions: Vec<_> = sessions.into_iter().collect();
                players.retain(|player| sessions.contains(&player.session));
                for session in sessions {
                    if !players.iter().any(|player| player.session == session) {
                        next_id += 1;
                        let player = Current::new(session, next_id, events);
                        // At startup recency is unknown; Windows breaks ties. A
                        // newly connected player later can take over if playing.
                        if initialized {
                            player.playback_order.fetch_max(
                                events.order.fetch_add(1, Ordering::AcqRel) + 1,
                                Ordering::Release,
                            );
                        }
                        players.push(player);
                    }
                }
                initialized = true;
            }
        }
        for player in &mut players {
            let changed = player.dirty.swap(0, Ordering::AcqRel);
            player.needs_track |= changed & TRACK != 0;
            if changed & PLAYBACK != 0 {
                let status = player
                    .session
                    .GetPlaybackInfo()
                    .and_then(|info| info.PlaybackStatus())
                    .ok();
                player.plays(status == Some(Status::Playing));
                player.choice.observe(
                    matches!(
                        status,
                        Some(Status::Playing | Status::Paused | Status::Changing)
                    ),
                    status == Some(Status::Playing),
                    player.playback_order.load(Ordering::Acquire),
                );
            }
        }
        let candidates: Vec<_> = players.iter().map(|player| player.choice).collect();
        let system = manager.GetCurrentSession().ok().and_then(|session| {
            players
                .iter()
                .find(|player| player.session == session)
                .map(|player| player.choice.id)
        });
        if let Some((id, order)) = requests
            .selection
            .lock()
            .ok()
            .and_then(|mut choice| choice.take())
        {
            selection.select(id, order, &candidates);
        }
        let previous = selection.selected;
        let selected = selection.update(&candidates, system);
        let switched = previous != selected;
        let progress = progress.load(Ordering::Acquire);
        for player in &mut players {
            player.watch_timeline(progress && Some(player.choice.id) == selected, events);
        }
        let available: Vec<_> = players
            .iter()
            .filter(|player| player.choice.available)
            .map(|player| Player {
                id: player.choice.id,
                name: player.name.clone(),
                icon: player.icon.clone(),
                playing: player.choice.playing,
            })
            .collect();
        let mut current = players
            .iter_mut()
            .find(|player| Some(player.choice.id) == selected);
        if let Some(active) = &mut current {
            if switched || active.needs_track {
                let other = active.update_track();
                active.needs_track = false;
                if switched || other {
                    generation = generation.wrapping_add(1);
                }
            }
        }
        let latest = current
            .as_ref()
            .and_then(|active| active.snapshot(generation, progress))
            .map(|mut track| {
                track.players = available;
                track
            });
        if let Ok(mut snapshot) = state.lock() {
            if *snapshot != latest {
                *snapshot = latest;
                drop(snapshot);
                if alive.load(Ordering::Acquire) {
                    wake();
                }
            }
        }
        let mut navigated = false;
        for (target, control) in requests.buttons.try_iter().take(4) {
            if !alive.load(Ordering::Acquire) {
                break;
            }
            let ready = target == generation
                && events.dirty.load(Ordering::Acquire) & (SESSION | TRACK | PLAYBACK) == 0;
            if let Some(active) = current
                .as_deref()
                .filter(|active| ready && session_is_live(&manager, &active.session))
            {
                active.command(control);
                navigated |= matches!(control, Control::Previous | Control::Next);
            }
        }
        let seek = requests
            .seek
            .lock()
            .ok()
            .and_then(|mut mailbox| mailbox.pending.take());
        if let Some(seek) = seek {
            let ready = alive.load(Ordering::Acquire)
                && !navigated
                && seek.generation == generation
                && events.dirty.load(Ordering::Acquire) & (SESSION | TRACK | PLAYBACK) == 0;
            let accepted = ready
                && current.as_deref().is_some_and(|active| {
                    session_is_live(&manager, &active.session) && active.seek(seek.fraction)
                });
            if let Ok(mut mailbox) = requests.seek.lock() {
                mailbox.completed = Some((seek.serial, accepted));
            }
            // Read once after this user action, including rejection or a player
            // that omits the timeline event. Never add a polling timer.
            events.mark(TIMELINE);
        }
    }
    if let Some(token) = sessions_event {
        let _ = manager.RemoveSessionsChanged(token);
    }
    if let Some(token) = current_event {
        let _ = manager.RemoveCurrentSessionChanged(token);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// Read-only: names an app from the ID Start lists it under, as the
    /// Explorer's is, without a package's `!`; an unknown ID keeps the
    /// former fallback.
    #[test]
    #[ignore = "reads the Start menu's app list"]
    fn native_a_session_is_named_after_the_app_start_lists() {
        // SAFETY: This test's own thread; never uninitialized while it runs.
        let _ = unsafe {
            windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_APARTMENTTHREADED,
            )
        };
        let explorer = source_name("Microsoft.Windows.Explorer");
        assert!(
            !explorer.is_empty() && explorer != "Microsoft.Windows",
            "{explorer}"
        );
        assert_eq!(source_name("Vanta.NoSuchApp"), "Vanta");
    }

    #[test]
    fn the_player_selector_wraps_and_selection_never_sends_transport_commands() -> TestResult {
        let mut track = Track::test_fixture();
        track.player = 1;
        track.players = vec![
            Player {
                id: 1,
                name: "Spotify".into(),
                icon: None,
                playing: true,
            },
            Player {
                id: 2,
                name: "Browser".into(),
                icon: None,
                playing: false,
            },
            Player {
                id: 3,
                name: "Video".into(),
                icon: None,
                playing: true,
            },
        ];
        assert_eq!(track.adjacent_player(-1), Some(3));
        assert_eq!(track.adjacent_player(1), Some(2));
        let mut watch = Watch::test_snapshot(track.clone());
        let (commands, requests) = mpsc::sync_channel(4);
        watch.commands = commands;
        watch.select(2);
        assert_eq!(
            *watch.selection.lock().map_err(|_| "selection poisoned")?,
            Some((2, 0))
        );
        assert!(
            requests.try_recv().is_err(),
            "choosing a player must not pause or play any session"
        );
        track.players.truncate(1);
        assert_eq!(track.adjacent_player(1), None);
        track.players.clear();
        assert_eq!(track.adjacent_player(-1), None);
        Ok(())
    }

    #[test]
    fn a_player_switch_invalidates_seek_and_content_even_for_identical_tracks() {
        let old = Track::test_fixture();
        let mut other = old.clone();
        other.player = 2;
        assert!(!old.same_seek_target(&other));
        assert!(!old.same_content(&other));
        assert!(!old.same_item(&other));
    }

    #[test]
    fn seeking_respects_nonzero_origins_player_limits_and_invalid_ranges() -> TestResult {
        let range = SeekRange::new(100, 1100, 300, 900).ok_or("seek range")?;
        assert_eq!(range.position(0.0), Some(300));
        assert_eq!(range.position(0.5), Some(600));
        assert_eq!(range.position(1.0), Some(900));
        assert_eq!(range.position(-10.0), Some(300));
        assert_eq!(range.position(10.0), Some(900));
        assert_eq!(range.position(f64::NAN), None);
        assert_eq!(range.position(f64::INFINITY), None);
        for (start, end, min, max) in [
            (0, 0, 0, 0),
            (10, 0, 0, 10),
            (0, 100, 0, 0),
            (0, 100, 90, 20),
            (i64::MIN, i64::MAX, 0, 1),
        ] {
            assert!(SeekRange::new(start, end, min, max).is_none());
        }
        let timeline = Track::test_fixture().timeline.ok_or("fixture")?;
        let preview = timeline.preview(0.5);
        assert_eq!(
            preview.position_at(Instant::now() + Duration::from_secs(90)),
            Duration::from_secs(120)
        );
        Ok(())
    }

    #[test]
    fn seek_mailbox_keeps_only_the_latest_destination_and_rejects_unavailable_progress(
    ) -> TestResult {
        let track = Track::test_fixture();
        let watch = Watch::test_snapshot(track.clone());
        let first = watch.seek(&track, 0.2).ok_or("first seek")?;
        let last = watch.seek(&track, 0.8).ok_or("last seek")?;
        assert!(last > first);
        assert!(watch.seek(&track, f64::NAN).is_none());
        assert!(watch.seek(&Track::default(), 0.5).is_none());
        let mut mailbox = watch.seek.lock().map_err(|_| "mailbox poisoned")?;
        let request = mailbox.pending.take().ok_or("latest destination")?;
        assert_eq!(request.serial, last);
        assert_eq!(request.fraction, 0.8);
        assert_eq!(request.generation, track.generation);
        assert!(mailbox.pending.is_none());
        mailbox.completed = Some((last, true));
        drop(mailbox);
        assert_eq!(watch.seek_result(last), Some(true));
        Ok(())
    }

    #[test]
    fn skipping_tracks_discards_a_queued_seek_but_pausing_does_not() -> TestResult {
        let track = Track::test_fixture();
        let mut watch = Watch::test_snapshot(track.clone());
        let (commands, requests) = mpsc::sync_channel(4);
        watch.commands = commands;
        watch.seek(&track, 0.8).ok_or("queued seek")?;
        watch.send(&track, Control::Next);
        assert!(matches!(requests.try_recv(), Ok((_, Control::Next))));
        assert!(watch
            .seek
            .lock()
            .map_err(|_| "mailbox poisoned")?
            .pending
            .is_none());
        let serial = watch.seek(&track, 0.4).ok_or("seek while paused")?;
        watch.send(&track, Control::PlayPause);
        assert!(watch
            .seek
            .lock()
            .map_err(|_| "mailbox poisoned")?
            .pending
            .is_some_and(|request| request.serial == serial));
        Ok(())
    }

    #[test]
    fn seeks_are_invalidated_by_track_changes_or_updated_seek_limits() {
        let track = Track::test_fixture();
        let mut next = track.clone();
        next.generation += 1; // Same session and even the same title can be a new track.
        assert!(!track.same_seek_target(&next));
        next = track.clone();
        if let Some(timeline) = &mut next.timeline {
            timeline.seek = SeekRange::new(0, 2_400_000_000, 600_000_000, 2_400_000_000);
        }
        assert!(!track.same_seek_target(&next));
        assert!(
            track.same_content(&next),
            "changing only range limits needs no visual rebuild"
        );
        next.timeline = None;
        assert!(
            !track.same_content(&next),
            "losing seek support removes the interactive hit area"
        );
    }

    #[test]
    fn progress_uses_source_age_and_playback_rate_then_clamps_at_both_ends() -> TestResult {
        let mut timeline = Timeline::new(
            300_000_000,
            1_500_000_000,
            450_000_000,
            Duration::from_secs(5),
            2.0,
        )
        .ok_or("finite playing timeline")?;
        let anchor = Instant::now();
        timeline.recorded = anchor;
        assert_eq!(timeline.position_at(anchor), Duration::from_secs(25));
        assert_eq!(
            timeline.position_at(anchor + Duration::from_secs(10)),
            Duration::from_secs(45)
        );
        assert!(timeline.advancing(anchor));
        assert_eq!(
            timeline.position_at(anchor + Duration::from_secs(100)),
            Duration::from_secs(120)
        );
        assert!(!timeline.advancing(anchor + Duration::from_secs(100)));
        timeline.rate = -2.0;
        assert_eq!(
            timeline.position_at(anchor + Duration::from_secs(100)),
            Duration::ZERO
        );
        assert!(!timeline.advancing(anchor + Duration::from_secs(100)));
        Ok(())
    }

    /// The same song said twice (its picture came late) is the same one: a
    /// seek under way is still for it, and its picture stays.
    #[test]
    fn a_track_said_again_is_the_same_track() {
        let picture = |shade: u8| {
            Some(Arc::new(IconImage {
                width: 1,
                height: 1,
                bgra: vec![shade; 4],
            }))
        };
        let song = |title: &str, artwork| Item {
            title: title.into(),
            artist: "Artist".into(),
            album: "Album".into(),
            artwork,
        };
        let mut item = Item::default();
        assert!(item.take(song("One", None)));
        assert!(!item.take(song("One", picture(1))), "only its picture came");
        let drawn = item.artwork.clone().unwrap();
        // The same picture again, then none: what is drawn stays.
        for again in [picture(1), None] {
            assert!(!item.take(song("One", again)));
            assert!(Arc::ptr_eq(item.artwork.as_ref().unwrap(), &drawn));
        }
        assert!(!item.take(song("One", picture(2))));
        assert!(!Arc::ptr_eq(item.artwork.as_ref().unwrap(), &drawn));
        // Another song never keeps this one's picture.
        assert!(item.take(song("Two", None)));
        assert!(item.artwork.is_none());
        // Nothing said twice is not one song.
        assert!(item.take(Item::default()) && item.take(Item::default()));
    }

    /// After a seek the thumb stays where it was let go while the player
    /// still says the old place, and no longer.
    #[test]
    fn a_seek_holds_until_the_player_says_where_it_is() -> TestResult {
        let second = 10_000_000;
        let at = |position: i64| {
            Timeline::new(0, 200 * second, position * second, Duration::ZERO, 1.0).ok_or("timeline")
        };
        let to = Duration::from_secs(120);
        let soon = Duration::from_millis(500);
        let held = at(30)?.after_seek(to, soon);
        assert_eq!(held.position, Duration::from_millis(120_500));
        // The player is there, or nearly: what it says counts.
        assert_eq!(at(121)?.after_seek(to, soon).position.as_secs(), 121);
        // It never went there.
        let late = at(33)?.after_seek(to, SEEK_HOLDS);
        assert_eq!(late.position.as_secs(), 33);
        Ok(())
    }

    #[test]
    fn paused_live_and_invalid_timelines_do_not_invent_progress() -> TestResult {
        let paused = Timeline::new(0, 900_000_000, 150_000_000, Duration::from_secs(300), 0.0)
            .ok_or("finite paused timeline")?;
        assert_eq!(
            paused.position_at(paused.recorded + Duration::from_secs(60)),
            Duration::from_secs(15)
        );
        assert!(!paused.advancing(paused.recorded));
        for (start, end) in [(0, 0), (100, 20), (i64::MIN, i64::MAX)] {
            assert!(Timeline::new(start, end, 0, Duration::ZERO, 1.0).is_none());
        }
        let normalized = Timeline::new(0, 900_000_000, -1, Duration::ZERO, f64::NAN)
            .ok_or("normalized timeline")?;
        assert_eq!(normalized.position_at(normalized.recorded), Duration::ZERO);
        Ok(())
    }

    #[test]
    fn timeline_utc_age_ignores_missing_or_future_timestamps() {
        const UNIX_OFFSET: i64 = 116_444_736_000_000_000;
        let now = UNIX_EPOCH + Duration::from_secs(100);
        assert_eq!(
            timeline_age(UNIX_OFFSET + 970_000_000, now),
            Duration::from_secs(3)
        );
        assert_eq!(
            timeline_age(UNIX_OFFSET + 1_010_000_000, now),
            Duration::ZERO
        );
        assert_eq!(timeline_age(0, now), Duration::ZERO);
    }

    #[test]
    fn progress_visibility_wakes_the_worker_only_when_it_changes() {
        let (wake, inbox) = mpsc::sync_channel(1);
        let (commands, _requests) = mpsc::sync_channel(4);
        let watch = Watch {
            alive: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(None)),
            events: Events {
                wake,
                dirty: Arc::new(AtomicU8::new(0)),
                order: Arc::new(AtomicU64::new(0)),
            },
            commands,
            seek: Arc::new(Mutex::new(SeekMailbox::default())),
            progress: Arc::new(AtomicBool::new(false)),
            selection: Arc::new(Mutex::new(None)),
        };
        watch.show_progress(false);
        assert!(inbox.try_recv().is_err());
        watch.show_progress(true);
        assert!(inbox.try_recv().is_ok());
        watch.show_progress(true);
        assert!(inbox.try_recv().is_err());
        watch.show_progress(false);
        assert!(inbox.try_recv().is_ok());
    }

    #[test]
    fn a_position_update_does_not_invalidate_track_content_but_transport_changes_do() {
        let old = Track::test_fixture();
        let mut new = old.clone();
        new.timeline = Timeline::new(0, 2_400_000_000, 840_000_000, Duration::ZERO, 1.0).map(
            |mut timeline| {
                timeline.seek = old.timeline.and_then(|timeline| timeline.seek);
                timeline
            },
        );
        assert!(old.same_content(&new));
        new.playing = false;
        assert!(!old.same_content(&new));
    }

    #[test]
    fn a_track_without_its_own_artwork_has_none() {
        assert!(artwork(&Track::default()).is_none());
        let track = Track {
            artwork: Some(Arc::new(IconImage {
                width: 1,
                height: 1,
                bgra: vec![0; 4],
            })),
            ..Track::default()
        };
        assert_eq!(artwork(&track).map(|image| image.width), Some(1));
    }

    #[test]
    #[ignore = "Read-only artwork probe of the current Windows media session"]
    fn native_artwork_stream_stays_on_its_apartment() -> windows::core::Result<()> {
        // SAFETY: Initialize this test thread's apartment and release it
        // after every WinRT object below has been dropped.
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        (|| {
            use windows::{
                core::Interface,
                Storage::Streams::{
                    DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference,
                },
            };
            // Muelle wrote its bundled picture here; VANTA's icon stands in.
            let check_stream = || -> Option<()> {
                let stream = InMemoryRandomAccessStream::new().ok()?;
                let writer =
                    DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0).ok()?).ok()?;
                writer
                    .WriteBytes(include_bytes!("../../../assets/icon-256.png"))
                    .ok()?;
                complete(writer.StoreAsync().ok()?)?;
                let reference = RandomAccessStreamReference::CreateFromStream(&stream).ok()?;
                let image = read_artwork(reference.cast().ok()?)?;
                assert!(image.width > 0 && image.width <= ARTWORK && image.width == image.height);
                Some(())
            };
            assert!(
                check_stream().is_some(),
                "Known local thumbnail stream did not decode"
            );
            let Some(manager) = Manager::RequestAsync().ok().and_then(complete) else {
                return;
            };
            if let Ok(session) = manager.GetCurrentSession() {
                let (wake, _inbox) = mpsc::sync_channel(1);
                let events = Events {
                    wake,
                    dirty: Arc::new(AtomicU8::new(0)),
                    order: Arc::new(AtomicU64::new(0)),
                };
                let mut current = Current::new(session, 1, &events);
                current.update_track();
                current.watch_timeline(true, &events);
                assert!(current.timeline_event.is_some());
                if let Some(track) = current.snapshot(1, true) {
                    if let Some(timeline) = track.timeline {
                        eprintln!(
                            "Native timeline: {} / {} seconds",
                            timeline.position_at(Instant::now()).as_secs(),
                            timeline.duration.as_secs()
                        );
                    } else {
                        eprintln!("Current session does not publish a finite timeline");
                    }
                }
                current.watch_timeline(false, &events);
                assert!(current.timeline_event.is_none());
                if let Some(image) = &current.item.artwork {
                    assert!(image.width <= ARTWORK && image.height <= ARTWORK);
                    eprintln!("Windows media artwork: {}x{}", image.width, image.height);
                } else {
                    eprintln!("Current session provides no readable artwork");
                }
            } else {
                eprintln!("No active media session");
            }
        })();
        // SAFETY: Balances this thread's successful initialization.
        unsafe {
            RoUninitialize();
        }
        Ok(())
    }

    #[test]
    #[ignore = "Requires the Windows media session service"]
    fn windows_media_manager_responds_in_mta() -> windows::core::Result<()> {
        // SAFETY: Initialize this test thread's apartment and release it
        // after the manager has been dropped.
        unsafe {
            RoInitialize(RO_INIT_MULTITHREADED)?;
        }
        let manager = Manager::RequestAsync().ok().and_then(complete);
        let connected = manager
            .as_ref()
            .is_some_and(|manager| manager.GetSessions().is_ok());
        drop(manager);
        // SAFETY: Balances this thread's successful initialization.
        unsafe {
            RoUninitialize();
        }
        assert!(connected);
        Ok(())
    }
}
