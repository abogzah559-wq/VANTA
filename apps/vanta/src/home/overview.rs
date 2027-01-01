//! The Overview page (`03` F2.3), after the dashboard block of
//! obsidianui.dev: one grid of four columns. Its first row is four tiles,
//! the processor, the graphics card, the memory and the game, each a name,
//! a large figure, a line under it and a sparkline of the last minute;
//! under them the busiest apps beside the drives, the network beside the
//! system's summary; last, what VANTA is doing, each with its switch.
//!
//! It reads once a second while it is seen ([`Overview::set_watching`]:
//! the window shown, not minimized, the page chosen) and not at all
//! otherwise (`01` §5). Its figures change in place (`02` §5: live numbers
//! do not animate). A sparkline keeps its last minute while VANTA runs:
//! the page opens with it, and it goes on with the next reading.
//!
//! What VANTA is doing comes from the features themselves
//! ([`provide`]). One that does not exist yet is absent from the page
//! (`01` §8); development builds show it, "Under construction", with no
//! switch.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Grid, GridCell, Kind, NodeId, Props, Size, Stack, Track, Tree};
use vanta_ui::text::Style;
use vanta_ui::tokens::{icon, space, TEXT_PRIMARY, TEXT_SECONDARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::chart::{BarMeter, Sparkline};
use vanta_ui::widgets::choice::Toggle;
use vanta_ui::widgets::frame::{Card, SettingGroup, SettingRow, Trailing};
use vanta_ui::widgets::label::{Label, Value};
use vanta_ui::widgets::picture::{Picture, Pixels};
use vanta_ui::widgets::status::Tone;
use vanta_ui::widgets::{Context, Widget};
use windows::core::Result;

use super::page::Frame;
use crate::i18n::{tr, trf};
use crate::sensors::{self, Drive, Game, Reading, Watch};

/// Readings a sparkline holds: the last minute.
pub const HISTORY: usize = 60;
/// The busiest apps listed.
const APPS: usize = 5;
/// A row of a card's list, DIPs.
const ROW: f32 = 32.0;
/// The columns of an app's processor share and memory, DIPs.
/// A drive's bar turns amber past this share (the Gallery's storage card).
const FULL: f64 = 0.9;
/// A tile's figure: large, its digits all one width (`02` §2).
const FIGURE: Style = Style::DISPLAY.number();

/// The figure of what has none.
const NONE: &str = "—";

const GIB: f64 = 1_073_741_824.0;
const MIB: f64 = 1_048_576.0;
/// The busiest apps' figures.
const FIGURE_COLUMN: Style = Style::BODY.number();

// ----------------------------------------------------------------- texts

/// "13%".
pub fn percent(v: f64) -> String {
    trf("{}%", &[&v.round()])
}

/// Memory used of the whole, as 0.1.0 wrote it: "7.1 / 16 GB".
pub fn used_of(used: u64, total: u64) -> String {
    trf(
        "{} / {} GB",
        &[
            &format!("{:.1}", used as f64 / GIB),
            &(total as f64 / GIB).round(),
        ],
    )
}

/// A drive's size as Explorer writes it, three figures: "9.53 GB",
/// "21.4 GB", "119 GB", "1.86 TB".
pub fn size(bytes: u64) -> String {
    let three = |v: f64| {
        if v >= 100.0 {
            format!("{v:.0}")
        } else if v >= 10.0 {
            format!("{v:.1}")
        } else {
            format!("{v:.2}")
        }
    };
    let gb = bytes as f64 / GIB;
    if gb < 1000.0 {
        trf("{} GB", &[&three(gb)])
    } else {
        trf("{} TB", &[&three(gb / 1024.0)])
    }
}

/// What is left on a drive, as Explorer says it under the drive's bar.
pub fn free_of(drive: &Drive) -> String {
    trf(
        "{} free of {}",
        &[
            &size(drive.total.saturating_sub(drive.used)),
            &size(drive.total),
        ],
    )
}

/// A drive as Explorer names it: "Windows (C:)", "Local Disk (D:)".
pub fn drive_name(drive: &Drive) -> String {
    let label = if drive.label.is_empty() {
        tr("Local Disk")
    } else {
        &drive.label
    };
    format!("{label} ({})", drive.letter)
}

/// A rate, as 0.1.0 wrote it: "2.4 Mb/s".
pub fn megabits(bits: f64) -> String {
    trf("{} Mb/s", &[&format!("{:.1}", bits / 1e6)])
}

/// An app's memory: "457 MB".
pub fn megabytes(bytes: u64) -> String {
    trf("{} MB", &[&(bytes as f64 / MIB).round()])
}

/// How long Windows has been on: "7 h 31 min".
pub fn on_for(up: Duration) -> String {
    let minutes = up.as_secs() / 60;
    trf("{} h {} min", &[&(minutes / 60), &(minutes % 60)])
}

/// Windows as Settings → About names it: "Windows 11 Home 25H2
/// (26300.7462)".
pub fn windows_name(system: &sensors::System) -> String {
    let mut name = system.windows.clone();
    if !system.version.is_empty() {
        name = format!("{name} {}", system.version);
    }
    if !system.build.is_empty() {
        name = format!("{name} ({})", system.build);
    }
    name
}

/// Each tile's figure and the line under it: a share not read yet is 0%, a
/// card without counters is idle, and with no game there is no frame rate.
pub fn tiles(r: &Reading) -> [(String, String); 4] {
    let idle = || tr("Idle").to_owned();
    let cpu = (percent(r.cpu.unwrap_or(0.0)), r.system.processor.clone());
    let gpu = match &r.gpu {
        Some(g) => (g.load.map_or_else(idle, percent), g.name.clone()),
        None => (idle(), tr("Not available on this PC").to_owned()),
    };
    let memory = (
        percent(if r.memory.total > 0 {
            100.0 * r.memory.used as f64 / r.memory.total as f64
        } else {
            0.0
        }),
        used_of(r.memory.used, r.memory.total),
    );
    let game = match &r.game {
        Game::Playing { name, fps, .. } => (trf("{} FPS", &[&fps.round()]), name.clone()),
        Game::None => (NONE.to_owned(), tr("No game running").to_owned()),
        Game::Unknown => (
            NONE.to_owned(),
            tr("The VANTA FPS service is not running").to_owned(),
        ),
    };
    [cpu, gpu, memory, game]
}

// -------------------------------------------------------------- features

/// What the strip shows of what VANTA is doing (`03` F2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// VANTA's own taskbar.
    Bar,
    /// Instant replay, armed.
    Replay,
    /// The microphone's processing.
    Microphone,
    /// The readings over games.
    Overlay,
}

impl Slot {
    pub const ALL: [Self; 4] = [Self::Bar, Self::Replay, Self::Microphone, Self::Overlay];

    /// Its icon: its page's in the sidebar.
    pub fn icon(self) -> Icon {
        match self {
            Self::Bar => Icon::Monitor,
            Self::Replay => Icon::Video,
            Self::Microphone => Icon::Mic,
            Self::Overlay => Icon::Gauge,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Bar => tr("VANTA bar"),
            Self::Replay => tr("Instant replay"),
            Self::Microphone => tr("Microphone"),
            Self::Overlay => tr("Overlay"),
        }
    }
}

/// A feature the strip shows, from its own item.
pub trait Feature {
    fn is_on(&self) -> bool;
    /// What it is doing now, in the UI's language.
    fn state(&self) -> String;
    /// The user turned it on or off from the strip.
    fn set_on(&self, on: bool);
}

thread_local! {
    static FEATURES: RefCell<Vec<(Slot, Rc<dyn Feature>)>> = RefCell::default();
    /// The pages that read: a reading posted to the UI thread finds its
    /// page by its number.
    static LIVE: RefCell<Vec<(u64, Weak<Inner>)>> = RefCell::default();
    /// What the sparklines show: kept when the window closes, and its page
    /// with it.
    static KEPT: RefCell<History> = RefCell::default();
}

/// `feature` fills `slot` on pages made from now on.
pub fn provide(slot: Slot, feature: Rc<dyn Feature>) {
    FEATURES.with_borrow_mut(|f| {
        f.retain(|(s, _)| *s != slot);
        f.push((slot, feature));
    });
}

/// `slot` is empty again.
pub fn withdraw(slot: Slot) {
    FEATURES.with_borrow_mut(|f| f.retain(|(s, _)| *s != slot));
}

fn provided(slot: Slot) -> Option<Rc<dyn Feature>> {
    FEATURES.with_borrow(|f| {
        f.iter()
            .find(|(s, _)| *s == slot)
            .map(|(_, f)| Rc::clone(f))
    })
}

/// The strip's slots: those with a feature; the others too in
/// development builds.
fn slots() -> Vec<(Slot, Option<Rc<dyn Feature>>)> {
    Slot::ALL
        .into_iter()
        .filter_map(|s| match provided(s) {
            Some(f) => Some((s, Some(f))),
            None if cfg!(debug_assertions) => Some((s, None)),
            None => None,
        })
        .collect()
}

// ----------------------------------------------------------------- model

/// The last minute of each tile's readings.
#[derive(Default)]
struct History {
    cpu: VecDeque<f64>,
    gpu: VecDeque<f64>,
    memory: VecDeque<f64>,
    fps: VecDeque<f64>,
}

impl History {
    /// Keeps the reading's numbers as the tiles show them (whole percents,
    /// whole frames): a line whose numbers stay the same is not drawn
    /// again.
    fn add(&mut self, r: &Reading) {
        let push = |q: &mut VecDeque<f64>, v: f64| {
            if q.len() == HISTORY {
                q.pop_front();
            }
            q.push_back(v.round());
        };
        if let Some(v) = r.cpu {
            push(&mut self.cpu, v);
        }
        if let Some(v) = r.gpu.as_ref().and_then(|g| g.load) {
            push(&mut self.gpu, v);
        }
        if r.memory.total > 0 {
            push(
                &mut self.memory,
                100.0 * r.memory.used as f64 / r.memory.total as f64,
            );
        }
        match &r.game {
            Game::Playing { fps, .. } => push(&mut self.fps, *fps),
            _ => self.fps.clear(),
        }
    }

    fn lines(&self) -> [Vec<f64>; 4] {
        [&self.cpu, &self.gpu, &self.memory, &self.fps].map(|q| q.iter().copied().collect())
    }
}

/// The Overview (see the module): what it read, kept across the window's
/// builds. Cloning gives another handle to the same one.
#[derive(Clone)]
pub struct Overview(Rc<Inner>);

/// A program and an icon size in pixels.
type IconKey = (PathBuf, u32);

struct Inner {
    id: u64,
    watch: RefCell<Option<Watch>>,
    latest: RefCell<Option<Reading>>,
    readings: Cell<u64>,
    /// Programs' icons, by program and size in pixels; none when it has
    /// none.
    icons: RefCell<HashMap<IconKey, Option<Rc<Pixels>>>>,
    asked: RefCell<HashSet<IconKey>>,
    shown: RefCell<Option<Shown>>,
    /// Builds the window again (a drive came or went).
    rebuild: RefCell<Option<Rc<dyn Fn()>>>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let id = self.id;
        let _ = LIVE.try_with(|l| {
            if let Ok(mut l) = l.try_borrow_mut() {
                l.retain(|(i, _)| *i != id);
            }
        });
    }
}

/// A tile's parts.
struct Tile {
    figure: Value,
    caption: Value,
    line: Sparkline,
}

struct AppRow {
    picture: Picture,
    name: Value,
    share: Value,
    memory: Value,
}

struct DriveRow {
    letter: String,
    name: Value,
    meter: BarMeter,
    free: Value,
}

struct StateRow {
    feature: Rc<dyn Feature>,
    slot: Slot,
    row: SettingRow,
    toggle: Toggle,
    /// What its row says now.
    state: RefCell<String>,
}

impl StateRow {
    /// Its row says what the feature is doing, when that changed.
    fn say(&self) -> Result<()> {
        let now = self.feature.state();
        if *self.state.borrow() == now {
            return Ok(());
        }
        self.row.set_text(self.slot.title(), Some(&now))?;
        *self.state.borrow_mut() = now;
        Ok(())
    }
}

/// What a build made.
struct Shown {
    cx: Rc<Context>,
    tiles: Vec<Tile>,
    apps: Vec<AppRow>,
    drives: Vec<DriveRow>,
    /// The connection, download and upload.
    network: [Value; 3],
    /// Windows, the motherboard, the memory installed, the time on.
    system: [Value; 4],
    states: Vec<StateRow>,
    strip: Vec<(Slot, SettingRow)>,
}

impl Default for Overview {
    fn default() -> Self {
        Self::new()
    }
}

impl Overview {
    pub fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let inner = Rc::new(Inner {
            id,
            watch: RefCell::default(),
            latest: RefCell::default(),
            readings: Cell::new(0),
            icons: RefCell::default(),
            asked: RefCell::default(),
            shown: RefCell::default(),
            rebuild: RefCell::default(),
        });
        LIVE.with_borrow_mut(|l| {
            l.retain(|(_, w)| w.strong_count() > 0);
            l.push((id, Rc::downgrade(&inner)));
        });
        Self(inner)
    }

    /// How many pages on this thread are alive: made and not dropped.
    pub fn alive() -> usize {
        LIVE.with_borrow(|l| l.iter().filter(|(_, w)| w.strong_count() > 0).count())
    }

    /// `f` builds the window again (when a drive comes or goes).
    pub fn on_rebuild(&self, f: impl Fn() + 'static) {
        *self.0.rebuild.borrow_mut() = Some(Rc::new(f));
    }

    /// It reads while `on` (see the module).
    pub fn set_watching(&self, on: bool) {
        if on == self.watching() {
            return;
        }
        if !on {
            self.0.watch.borrow_mut().take();
            return;
        }
        let Some(poster) = self
            .0
            .shown
            .borrow()
            .as_ref()
            .and_then(|s| s.cx.ui.poster().ok())
        else {
            return;
        };
        let id = self.0.id;
        let watch = sensors::watch(move |r| {
            let r = r.clone();
            // A reading a second: assistive technology reads the numbers
            // when it asks, with no event for each.
            poster.post_quiet(move || deliver(id, r));
        });
        *self.0.watch.borrow_mut() = Some(watch);
    }

    pub fn watching(&self) -> bool {
        self.0.watch.borrow().is_some()
    }

    /// Readings it has shown.
    pub fn readings(&self) -> u64 {
        self.0.readings.get()
    }

    /// The tiles' figures as shown.
    pub fn figures(&self) -> Vec<String> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|s| s.tiles.iter().map(|t| t.figure.text()).collect())
            .unwrap_or_default()
    }

    /// What each tile's sparkline shows, oldest first.
    pub fn lines(&self) -> Vec<Vec<f64>> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|s| s.tiles.iter().map(|t| t.line.values()).collect())
            .unwrap_or_default()
    }

    /// The busiest apps' names as shown.
    pub fn apps(&self) -> Vec<String> {
        self.0
            .shown
            .borrow()
            .as_ref()
            .map(|s| s.apps.iter().map(|a| a.name.text()).collect())
            .unwrap_or_default()
    }

    /// The strip's rows, and the switch of each that has one.
    pub fn strip(&self) -> Vec<(Slot, SettingRow, Option<Toggle>)> {
        let shown = self.0.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Vec::new();
        };
        s.strip
            .iter()
            .map(|(slot, row)| {
                let toggle = s
                    .states
                    .iter()
                    .find(|st| st.slot == *slot)
                    .map(|st| st.toggle.clone());
                (*slot, row.clone(), toggle)
            })
            .collect()
    }

    /// Makes the page's content into `frame`.
    pub fn build(&self, b: &mut Builder, frame: &Frame) -> Result<()> {
        let cx = Rc::clone(b.cx());
        let grid = b.tree().add(
            Kind::Grid(Grid::new(vec![Track::Flex(1.0); 4]).gaps(space::CARD_GAP, space::CARD_GAP)),
            Props::aligned(Align::Stretch, Align::Start),
        );
        b.tree().append(frame.groups(), grid);

        // The tiles.
        let mut tiles = Vec::new();
        // Each title after its icon, as the reference's tiles.
        for (i, (title, glyph)) in [
            (tr("Processor"), Icon::Cpu),
            (tr("Graphics card"), Icon::Gpu),
            (tr("Memory"), Icon::MemoryStick),
            (tr("Game"), Icon::Gamepad2),
        ]
        .into_iter()
        .enumerate()
        {
            let content = card(b, grid, GridCell::at(0, i), space::SCALE[2])?;
            let label =
                Label::new(&cx, b.tree(), title, Style::BODY, TEXT_SECONDARY).icon(b.tree(), glyph);
            append(b, content, label.node());
            b.still(label);
            let figure = Value::new(&cx, b.tree(), "", FIGURE, TEXT_PRIMARY);
            append_wide(b, content, figure.node());
            b.still(figure.clone());
            let caption = Value::new(&cx, b.tree(), "", Style::CAPTION, TEXT_SECONDARY);
            append_wide(b, content, caption.node());
            b.still(caption.clone());
            let mut line = Sparkline::new(&cx, b.tree(), title)?.capacity(HISTORY);
            if i < 3 {
                // Shares: drawn on the whole scale, so that 2% looks calm.
                line = line.range(0.0, 100.0);
            }
            append_wide(b, content, line.node());
            b.still(line.clone());
            tiles.push(Tile {
                figure,
                caption,
                line,
            });
        }

        // The busiest apps.
        let content = titled(b, grid, GridCell::at(1, 0).span(1, 2), tr("Busiest apps"))?;
        let rows = column(b, content, 0.0);
        // Each figure's column as wide as the widest it shows in this
        // language ("100%", five digits of megabytes): Arabic's unit is
        // longer than "MB".
        let widest = |text: String| -> Result<f32> {
            let size = cx
                .text
                .measure(&text, FIGURE_COLUMN, cx.para(), f32::INFINITY)?;
            Ok(size.w.ceil())
        };
        let share_column = widest(percent(100.0))?;
        let memory_column = widest(megabytes((99_999.0 * MIB) as u64))?;
        let mut apps = Vec::new();
        for _ in 0..APPS {
            let row = row(b, rows);
            let picture = Picture::new(&cx, b.tree(), icon::BOX);
            append(b, row, picture.node());
            b.still(picture.clone());
            let name = Value::new(&cx, b.tree(), "", Style::BODY, TEXT_PRIMARY);
            append(b, row, name.node());
            set_flex(b.tree(), name.node());
            b.still(name.clone());
            let share = fixed(b, row, share_column);
            let memory = fixed(b, row, memory_column);
            apps.push(AppRow {
                picture,
                name,
                share,
                memory,
            });
        }

        // The drives.
        let content = titled(b, grid, GridCell::at(1, 2).span(1, 2), tr("Storage"))?;
        let list = self
            .0
            .latest
            .borrow()
            .as_ref()
            .map_or_else(sensors::drives, |r| r.drives.clone());
        let mut drives = Vec::new();
        for d in &list {
            let lines = column(b, content, space::SCALE[2]);
            let name = Value::new(&cx, b.tree(), drive_name(d), Style::BODY, TEXT_PRIMARY);
            append_wide(b, lines, name.node());
            b.still(name.clone());
            let meter = BarMeter::new(&cx, b.tree(), &drive_name(d), share(d))?;
            append_wide(b, lines, meter.node());
            b.still(meter.clone());
            let free = Value::new(&cx, b.tree(), "", Style::CAPTION, TEXT_SECONDARY);
            append_wide(b, lines, free.node());
            b.still(free.clone());
            drives.push(DriveRow {
                letter: d.letter.clone(),
                name,
                meter,
                free,
            });
        }

        // The network and the system.
        let content = titled(b, grid, GridCell::at(2, 0).span(1, 2), tr("Network"))?;
        let network = pairs(b, content, [tr("Connection"), tr("Download"), tr("Upload")]);
        let content = titled(b, grid, GridCell::at(2, 2).span(1, 2), tr("System"))?;
        let system = pairs(
            b,
            content,
            [tr("Windows"), tr("Motherboard"), tr("Memory"), tr("On for")],
        );

        // What VANTA is doing.
        let mut states = Vec::new();
        let mut strip = Vec::new();
        let slots = slots();
        if !slots.is_empty() {
            let column = b.tree().add(
                Kind::Stack(Stack::column().gap(space::SCALE[3])),
                Props {
                    cell: GridCell::at(3, 0).span(1, 4),
                    align: Some((Align::Stretch, Align::Start)),
                    ..Props::default()
                },
            );
            b.tree().append(grid, column);
            let label = Label::new(
                &cx,
                b.tree(),
                tr("What VANTA is doing"),
                Style::TITLE,
                TEXT_PRIMARY,
            )
            .heading();
            append(b, column, label.node());
            b.still(label);
            let mut rows = Vec::new();
            for (slot, feature) in slots {
                let row = match &feature {
                    Some(f) => {
                        let toggle = Toggle::new(&cx, b.tree(), "")?.on(f.is_on());
                        let state = RefCell::new(f.state());
                        let row = SettingRow::new(
                            &cx,
                            b.tree(),
                            Some(slot.icon()),
                            slot.title(),
                            Some(&state.borrow()),
                            Trailing::Toggle(toggle.clone()),
                        )?;
                        let st = StateRow {
                            feature: Rc::clone(f),
                            slot,
                            row: row.clone(),
                            toggle: toggle.clone(),
                            state,
                        };
                        // The switch's handler reaches its row through the
                        // page: the row holds the switch.
                        let (weak, feature) = (Rc::downgrade(&self.0), Rc::clone(f));
                        toggle.on_change(move |on| {
                            feature.set_on(on);
                            if let Some(inner) = weak.upgrade() {
                                if let Err(e) = Overview(inner).say(slot) {
                                    crate::log::error("overview", &e);
                                }
                            }
                        });
                        states.push(st);
                        row
                    }
                    None => SettingRow::new(
                        &cx,
                        b.tree(),
                        Some(slot.icon()),
                        slot.title(),
                        Some(tr("Under construction")),
                        Trailing::Nothing,
                    )?,
                };
                strip.push((slot, row.clone()));
                rows.push(row);
            }
            let group = SettingGroup::new(&cx, b.tree(), tr("What VANTA is doing"), rows)?;
            append_wide(b, column, group.node());
            b.live(group);
        }

        *self.0.shown.borrow_mut() = Some(Shown {
            cx,
            tiles,
            apps,
            drives,
            network,
            system,
            states,
            strip,
        });
        self.show()
    }

    /// The strip's row of `slot` says what its feature is doing.
    fn say(&self, slot: Slot) -> Result<()> {
        let shown = self.0.shown.borrow();
        match shown
            .as_ref()
            .and_then(|s| s.states.iter().find(|st| st.slot == slot))
        {
            Some(st) => st.say(),
            None => Ok(()),
        }
    }

    /// A reading arrived.
    fn on_reading(&self, r: Reading) {
        if !self.watching() {
            return;
        }
        let drives_changed = self.0.shown.borrow().as_ref().is_some_and(|s| {
            s.drives.len() != r.drives.len()
                || s.drives
                    .iter()
                    .zip(&r.drives)
                    .any(|(a, b)| a.letter != b.letter)
        });
        KEPT.with_borrow_mut(|h| h.add(&r));
        self.0.readings.set(self.0.readings.get() + 1);
        *self.0.latest.borrow_mut() = Some(r);
        if drives_changed {
            let rebuild = self.0.rebuild.borrow().clone();
            if let Some(f) = rebuild {
                f();
                return;
            }
        }
        if let Err(e) = self.show() {
            crate::log::error("overview", &e);
        }
        self.ask_icons();
    }

    /// Shows the latest reading and the history.
    fn show(&self) -> Result<()> {
        let shown = self.0.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        for st in &s.states {
            let on = st.feature.is_on();
            if st.toggle.is_on() != on {
                st.toggle.set_on(on)?;
            }
            st.say()?;
        }
        let lines = KEPT.with_borrow(History::lines);
        for (tile, values) in s.tiles.iter().zip(&lines) {
            if tile.line.values() != *values {
                tile.line.set_values(values)?;
            }
        }
        let latest = self.0.latest.borrow();
        let Some(r) = latest.as_ref() else {
            return Ok(());
        };
        for (tile, (figure, caption)) in s.tiles.iter().zip(tiles(r)) {
            tile.figure.set_text(&figure)?;
            tile.caption.set_text(&caption)?;
            tile.line.set_description(&figure);
        }
        let px = icon_pixels(&s.cx);
        let icons = self.0.icons.borrow();
        for (i, row) in s.apps.iter().enumerate() {
            match r.processes.get(i) {
                Some(p) => {
                    row.name.set_text(&p.name)?;
                    row.share.set_text(&percent(p.cpu))?;
                    row.memory.set_text(&megabytes(p.memory))?;
                    let key = (program_or_generic(p.exe.as_deref()), px);
                    row.picture.set_pixels(icons.get(&key).cloned().flatten())?;
                }
                None => {
                    for v in [&row.name, &row.share, &row.memory] {
                        v.set_text("")?;
                    }
                    row.picture.set_pixels(None)?;
                }
            }
        }
        for row in &s.drives {
            let Some(d) = r.drives.iter().find(|d| d.letter == row.letter) else {
                continue;
            };
            row.name.set_text(&drive_name(d))?;
            let free = free_of(d);
            row.free.set_text(&free)?;
            row.meter.set_text(&free);
            let share = share(d);
            // A tenth of a percent: the bar moves only when it shows.
            if (row.meter.value() - share).abs() >= 0.001 {
                row.meter.set_value(share)?;
            }
            row.meter.set_tone(if share > FULL {
                Tone::Warn
            } else {
                Tone::Accent
            })?;
        }
        let net = match &r.network {
            Some(n) => [n.name.clone(), megabits(n.receive), megabits(n.send)],
            None => [tr("Not connected").to_owned(), megabits(0.0), megabits(0.0)],
        };
        for (v, text) in s.network.iter().zip(net) {
            v.set_text(&text)?;
        }
        let board = if r.system.board.is_empty() {
            tr("Not available on this PC").to_owned()
        } else {
            r.system.board.clone()
        };
        let installed = trf("{} GB", &[&(r.system.installed as f64 / GIB).round()]);
        for (v, text) in
            s.system
                .iter()
                .zip([windows_name(&r.system), board, installed, on_for(r.up)])
        {
            v.set_text(&text)?;
        }
        Ok(())
    }

    /// Loads the icons of the apps shown that it has not got, on a thread
    /// of its own that ends when they are loaded.
    fn ask_icons(&self) {
        let Some(px) = self.0.shown.borrow().as_ref().map(|s| icon_pixels(&s.cx)) else {
            return;
        };
        let Some(poster) = self
            .0
            .shown
            .borrow()
            .as_ref()
            .and_then(|s| s.cx.ui.poster().ok())
        else {
            return;
        };
        let want: Vec<PathBuf> = {
            let latest = self.0.latest.borrow();
            let Some(r) = latest.as_ref() else {
                return;
            };
            let icons = self.0.icons.borrow();
            let mut asked = self.0.asked.borrow_mut();
            let mut want = Vec::new();
            for p in &r.processes {
                let path = program_or_generic(p.exe.as_deref());
                let key = (path.clone(), px);
                if !icons.contains_key(&key) && asked.insert(key) {
                    want.push(path);
                }
            }
            want
        };
        if want.is_empty() {
            return;
        }
        let id = self.0.id;
        let started = std::thread::Builder::new()
            .name("program icons".into())
            .spawn(move || {
                let got = icons::load(&want, px);
                poster.post(move || deliver_icons(id, px, got));
            });
        if let Err(e) = started {
            crate::log::error("overview", &e);
        }
    }
}

/// A reading posted to the UI thread reaches its page.
fn deliver(id: u64, r: Reading) {
    if let Some(o) = find(id) {
        o.on_reading(r);
    }
}

/// Icons loaded reach their page.
fn deliver_icons(id: u64, px: u32, got: Vec<(PathBuf, Option<Pixels>)>) {
    let Some(o) = find(id) else {
        return;
    };
    {
        let mut icons = o.0.icons.borrow_mut();
        let mut asked = o.0.asked.borrow_mut();
        for (path, pixels) in got {
            asked.remove(&(path.clone(), px));
            icons.insert((path, px), pixels.map(Rc::new));
        }
    }
    if let Err(e) = o.show() {
        crate::log::error("overview", &e);
    }
}

fn find(id: u64) -> Option<Overview> {
    LIVE.with_borrow(|l| {
        l.iter()
            .find(|(i, _)| *i == id)
            .and_then(|(_, w)| w.upgrade())
            .map(Overview)
    })
}

/// An app's icon's size, pixels.
fn icon_pixels(cx: &Context) -> u32 {
    (icon::BOX * cx.scale).round().max(1.0) as u32
}

/// The program whose icon an app shows: its own, or for a process with no
/// file of its own (System, Registry) the kernel's, which has no icon:
/// Windows shows the plain program icon for it.
fn program_or_generic(exe: Option<&Path>) -> PathBuf {
    exe.map_or_else(
        || {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            Path::new(&root).join(r"System32\ntoskrnl.exe")
        },
        Path::to_path_buf,
    )
}

/// How full a drive is, 0 to 1.
fn share(d: &Drive) -> f64 {
    if d.total == 0 {
        0.0
    } else {
        d.used as f64 / d.total as f64
    }
}

// ---------------------------------------------------------------- layout

fn append(b: &mut Builder, parent: NodeId, node: NodeId) {
    b.tree().append(parent, node);
}

/// Appends `node`, as wide as its column.
fn append_wide(b: &mut Builder, parent: NodeId, node: NodeId) {
    let tree = b.tree();
    tree.append(parent, node);
    let props = tree.props(node);
    tree.set_props(
        node,
        Props {
            align: Some((Align::Stretch, Align::Start)),
            ..props
        },
    );
}

fn set_flex(tree: &mut Tree, node: NodeId) {
    let props = tree.props(node);
    tree.set_props(node, Props { flex: 1.0, ..props });
}

/// A card in `cell` of `grid`, as high as its row: the node its content
/// goes in.
fn card(b: &mut Builder, grid: NodeId, cell: GridCell, gap: f32) -> Result<NodeId> {
    let cx = Rc::clone(b.cx());
    let card = Card::new(&cx, b.tree(), gap)?;
    let props = b.tree().props(card.node());
    b.tree().set_props(
        card.node(),
        Props {
            cell,
            align: Some((Align::Stretch, Align::Stretch)),
            ..props
        },
    );
    b.tree().append(grid, card.node());
    let content = card.content();
    b.still(card);
    Ok(content)
}

/// A card with a title, as the Gallery's cards.
fn titled(b: &mut Builder, grid: NodeId, cell: GridCell, title: &str) -> Result<NodeId> {
    let content = card(b, grid, cell, space::SCALE[4])?;
    let cx = Rc::clone(b.cx());
    let label = Label::new(&cx, b.tree(), title, Style::TITLE, TEXT_PRIMARY).heading();
    append(b, content, label.node());
    b.still(label);
    Ok(content)
}

fn column(b: &mut Builder, parent: NodeId, gap: f32) -> NodeId {
    let node = b
        .tree()
        .add(Kind::Stack(Stack::column().gap(gap)), Props::default());
    append_wide(b, parent, node);
    node
}

/// A row of a list: its parts side by side, in the middle of its height.
fn row(b: &mut Builder, parent: NodeId) -> NodeId {
    let node = b.tree().add(
        Kind::Stack(Stack::row().gap(space::SCALE[3]).align(Align::Center)),
        Props {
            min: Size::new(0.0, ROW),
            ..Props::default()
        },
    );
    append_wide(b, parent, node);
    node
}

/// A figure in a column `width` wide, at its end.
fn fixed(b: &mut Builder, row: NodeId, width: f32) -> Value {
    let cx = Rc::clone(b.cx());
    let v = Value::new(&cx, b.tree(), "", FIGURE_COLUMN, TEXT_SECONDARY).at_end();
    let props = b.tree().props(v.node());
    b.tree().set_props(
        v.node(),
        Props {
            min: Size::new(width, 0.0),
            max: Size::new(width, f32::INFINITY),
            ..props
        },
    );
    append(b, row, v.node());
    b.still(v.clone());
    v
}

/// Rows of a name and its value, the value at the row's end.
fn pairs<const N: usize>(b: &mut Builder, parent: NodeId, names: [&str; N]) -> [Value; N] {
    let cx = Rc::clone(b.cx());
    let rows = column(b, parent, 0.0);
    names.map(|name| {
        let r = row(b, rows);
        let label = Label::new(&cx, b.tree(), name, Style::BODY, TEXT_SECONDARY);
        append(b, r, label.node());
        b.still(label);
        let v = Value::new(&cx, b.tree(), "", Style::BODY, TEXT_PRIMARY).at_end();
        append(b, r, v.node());
        set_flex(b.tree(), v.node());
        b.still(v.clone());
        v
    })
}

// ----------------------------------------------------------------- icons

/// Programs' icons, from the shell, at the size they are drawn (the VANTA
/// bar's too, until `04` S1.4 gives it its own).
pub(crate) mod icons {
    use std::path::PathBuf;

    use vanta_ui::widgets::picture::Pixels;

    pub use win::Com;

    /// Each of `paths`' icon at `px` pixels square (none: Windows has none
    /// for it but its blank page), read by the bar's loader
    /// (`vanta_shell::icons`).
    pub fn load(paths: &[PathBuf], px: u32) -> Vec<(PathBuf, Option<Pixels>)> {
        let _com = win::Com::new();
        paths
            .iter()
            .map(|p| (p.clone(), win::icon(p, px)))
            .collect()
    }

    #[cfg(windows)]
    #[allow(unsafe_code)]
    mod win {
        use std::path::Path;

        use vanta_ui::widgets::picture::Pixels;
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        };

        /// COM on this thread while it lives.
        pub struct Com(bool);

        impl Com {
            pub fn new() -> Self {
                // SAFETY: undone by Drop on this thread when it succeeded.
                let ok = unsafe {
                    CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
                }
                .is_ok();
                Self(ok)
            }
        }

        impl Drop for Com {
            fn drop(&mut self) {
                if self.0 {
                    // SAFETY: pairs the successful CoInitializeEx above.
                    unsafe { CoUninitialize() };
                }
            }
        }

        /// `path`'s icon, `px` pixels square, as the taskbar draws it.
        pub fn icon(path: &Path, px: u32) -> Option<Pixels> {
            let icon = vanta_shell::icons::load_icon(&path.to_string_lossy(), px, false).ok()?;
            Some(Pixels {
                width: icon.width,
                height: icon.height,
                bgra: icon.bgra,
            })
        }
    }

    #[cfg(not(windows))]
    mod win {
        pub struct Com;
        impl Com {
            pub fn new() -> Self {
                Self
            }
        }
        pub fn icon(_: &std::path::Path, _: u32) -> Option<super::Pixels> {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn gb(v: f64) -> u64 {
        (v * GIB) as u64
    }

    #[test]
    fn sizes_are_written_as_explorer_writes_them() {
        assert_eq!(size(gb(9.534)), "9.53 GB");
        assert_eq!(size(gb(21.43)), "21.4 GB");
        assert_eq!(size(gb(119.2)), "119 GB");
        assert_eq!(size(gb(1905.0)), "1.86 TB");
        let d = Drive {
            letter: "C:".into(),
            label: String::new(),
            used: gb(100.0),
            total: gb(119.2),
        };
        assert_eq!(free_of(&d), "19.2 GB free of 119 GB");
        assert_eq!(drive_name(&d), "Local Disk (C:)");
    }

    #[test]
    fn readings_are_written_with_their_units() {
        assert_eq!(percent(13.49), "13%");
        assert_eq!(used_of(gb(7.12), gb(15.8)), "7.1 / 16 GB");
        assert_eq!(megabits(2_440_000.0), "2.4 Mb/s");
        assert_eq!(megabytes(457_908_224), "437 MB");
        assert_eq!(
            on_for(Duration::from_secs(7 * 3600 + 31 * 60 + 59)),
            "7 h 31 min"
        );
    }

    #[test]
    fn the_tiles_say_what_has_no_reading() {
        let r = Reading {
            cpu: None,
            memory: sensors::Memory {
                used: gb(4.0),
                total: gb(16.0),
            },
            gpu: None,
            game: Game::Unknown,
            processes: Vec::new(),
            drives: Vec::new(),
            network: None,
            up: Duration::ZERO,
            system: Arc::default(),
            hardware: None,
        };
        let t = tiles(&r);
        assert_eq!(t[0].0, "0%");
        assert_eq!(
            t[1],
            ("Idle".to_owned(), "Not available on this PC".to_owned())
        );
        assert_eq!(t[2].0, "25%");
        assert_eq!(
            t[3],
            (
                "—".to_owned(),
                "The VANTA FPS service is not running".to_owned()
            )
        );
        let r = Reading {
            game: Game::playing("Heaven", 143.6),
            ..r
        };
        assert_eq!(tiles(&r)[3], ("144 FPS".to_owned(), "Heaven".to_owned()));
    }

    #[test]
    fn a_minute_of_history_and_no_frame_rate_without_a_game() {
        let mut h = History::default();
        let mut r = Reading {
            cpu: Some(10.4),
            memory: sensors::Memory { used: 1, total: 4 },
            gpu: None,
            game: Game::playing("", 60.0),
            processes: Vec::new(),
            drives: Vec::new(),
            network: None,
            up: Duration::ZERO,
            system: Arc::default(),
            hardware: None,
        };
        for _ in 0..HISTORY + 5 {
            h.add(&r);
        }
        let [cpu, gpu, memory, fps] = h.lines();
        assert_eq!(
            (cpu.len(), gpu.len(), memory.len(), fps.len()),
            (HISTORY, 0, HISTORY, HISTORY)
        );
        assert_eq!((cpu[0], memory[0]), (10.0, 25.0));
        r.game = Game::None;
        h.add(&r);
        assert!(h.lines()[3].is_empty());
    }

    #[test]
    fn windows_is_named_as_about_names_it() {
        let s = sensors::System {
            windows: "Windows 11 Home".into(),
            version: "25H2".into(),
            build: "26300.7462".into(),
            ..Default::default()
        };
        assert_eq!(windows_name(&s), "Windows 11 Home 25H2 (26300.7462)");
    }

    #[test]
    fn a_feature_fills_its_slot_until_withdrawn() {
        struct On;
        impl Feature for On {
            fn is_on(&self) -> bool {
                true
            }
            fn state(&self) -> String {
                "on".into()
            }
            fn set_on(&self, _: bool) {}
        }
        provide(Slot::Replay, Rc::new(On));
        let s = slots();
        let replay = s.iter().find(|(slot, _)| *slot == Slot::Replay);
        assert!(replay.is_some_and(|(_, f)| f.is_some()));
        withdraw(Slot::Replay);
        assert!(provided(Slot::Replay).is_none());
        // A test build is a development build: every slot shows.
        assert_eq!(slots().len(), 4);
    }
}
