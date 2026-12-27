//! The island on a stage (`07` P9): a frame of a game drawn by code
//! ([`super::game_frame`]) and the island's open panel over it, where it
//! opens from the overlay's plate, with one of its pages in front. The
//! page is the panel's own ([`super::island_pages`]), drawn with made-up
//! data ([`Shared::sample`]): nothing is read from the PC, and it takes no
//! input.
//!
//! The stage stands for a screen as wide as itself, as the overlay's
//! ([`super::overlay_stage`]).

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::time::Duration;

use vanta_core::island::{Page, Timer, Todo, Todos};
use vanta_core::overlay::{Metric, Template};
use vanta_core::settings::Settings;
use vanta_shell::{accessories, audio, media};
use vanta_ui::glass::{self, Backdrop, Material};
use vanta_ui::layout::{Align, Insets, Kind, Props, Size, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::tokens::motion::POP;
use vanta_ui::tokens::Theme;
use vanta_ui::widgets::layer::Layer;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{Context, Widget};
use windows::core::{Interface, Result};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::island::Shared;
use super::island_pages::Pages;
use super::overlay;
use super::theme::{self, Backing, Place};
use super::tokens::island as t;
use super::tokens::overlay::EDGE_GAP;
use crate::i18n::tr;

/// The readings' last minute goes this far up and down, as a share of
/// each, and so many times.
const SWING: f64 = 0.12;
const WAVES: f64 = 3.0;

/// What a stage shows (see the module). Cloning gives another handle.
#[derive(Clone)]
pub struct Shown(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    stage: PreviewStage,
    settings: RefCell<Settings>,
    /// The page in front, whatever the panel opens on.
    page: Cell<Option<Page>>,
    drawn: RefCell<Option<Drawn>>,
}

/// A panel on the stage, and what must live while it shows.
struct Drawn {
    holder: ContainerVisual,
    _comes: Animated,
    page: Page,
    shared: Rc<Shared>,
    _glass: glass::Plate,
    _backing: Rc<Backing>,
    _cx: Rc<Context>,
    _tree: Tree,
    _layer: Layer,
    _scene: Scene,
    _pages: Pages,
}

impl Shown {
    /// `s`'s island on `stage`.
    pub fn new(cx: &Rc<Context>, stage: &PreviewStage, s: Settings) -> Result<Self> {
        let me = Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            stage: stage.clone(),
            settings: RefCell::new(s),
            page: Cell::new(None),
            drawn: RefCell::default(),
        }));
        stage.paint(super::game_frame::paint)?;
        // The stage keeps this: it must not keep the stage.
        let weak: Weak<Inner> = Rc::downgrade(&me.0);
        stage.on_size(move |_| {
            if let Some(Err(e)) = weak.upgrade().map(|me| me.draw()) {
                crate::log::error("island page", &e);
            }
        });
        Ok(me)
    }

    /// Shows `s`'s island; nothing is drawn again when it looks the same.
    pub fn show(&self, s: &Settings) -> Result<()> {
        {
            let old = self.0.settings.borrow();
            if old.island == s.island
                && old.overlay == s.overlay
                && old.themes == s.themes
                && old.thresholds == s.thresholds
            {
                return Ok(());
            }
        }
        *self.0.settings.borrow_mut() = s.clone();
        self.0.draw()
    }

    /// Shows `page` in front from now on, when the panel has it.
    pub fn turn_to(&self, page: Page) -> Result<()> {
        if self.0.page.replace(Some(page)) == Some(page) {
            return Ok(());
        }
        self.0.draw()
    }

    /// The page in front (tests).
    pub fn page(&self) -> Option<Page> {
        self.0.drawn.borrow().as_ref().map(|d| d.page)
    }

    /// The pages its dots stand for (tests).
    pub fn pages(&self) -> Vec<Page> {
        let drawn = self.0.drawn.borrow();
        drawn
            .as_ref()
            .map_or_else(Vec::new, |d| d.shared.pages.borrow().clone())
    }

    /// The settings it shows (tests).
    pub fn settings(&self) -> Settings {
        self.0.settings.borrow().clone()
    }
}

/// The panel in a stage of `stage` (its width and height, DIPs), open from
/// a plate `gap` from the screen's edges on the side `anchor` says, `size`
/// large: its top left, and how much of its size it is drawn at.
fn place(stage: (f32, f32), size: (f32, f32), gap: f32, anchor: (f32, f32)) -> ((f32, f32), f32) {
    let room = (stage.0 - 2.0 * gap, stage.1 - 2.0 * gap);
    let k = (room.0 / size.0).min(room.1 / size.1).clamp(0.1, 1.0);
    let at = |room: f32, size: f32, a: f32| gap + a * (room - size * k);
    (
        (at(room.0, size.0, anchor.0), at(room.1, size.1, anchor.1)),
        k,
    )
}

impl Inner {
    fn draw(&self) -> Result<()> {
        let (w, h) = self.stage.size();
        if w <= 0.0 || h <= 0.0 {
            return Ok(());
        }
        let s = self.settings.borrow().clone();
        let (island, o) = (&s.island, &s.overlay);
        let pages = island.shown();
        let page = self
            .page
            .get()
            .filter(|p| pages.contains(p))
            .unwrap_or_else(|| island.opens_on());

        let fused = matches!(o.template, Template::Notch | Template::Bar);
        let gap = if fused { 0.0 } else { EDGE_GAP * o.factor() };
        let factor = island.size.factor();
        let anchor = overlay::grows_from(o.placed());
        let ((x, y), k) = place((w, h), (t::WIDTH * factor, t::HEIGHT * factor), gap, anchor);
        let k = k * factor;
        let scale = self.cx.scale * k;

        let ui = &self.cx.ui;
        let holder = ui.compositor().CreateContainerVisual()?;
        holder.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        holder.SetSize(Vector2 {
            X: t::WIDTH,
            Y: t::HEIGHT,
        })?;
        holder.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
        holder.SetClip(&ui.compositor().CreateInsetClip()?)?;
        self.stage.content().Children()?.InsertAtTop(&holder)?;

        // Joined to the screen's edge it runs past it by its corners, as
        // the island's own does.
        let r = island.radius();
        let (more, up) = match (fused, anchor.1) {
            (true, a) if a < 0.25 => (r, r),
            (true, a) if a > 0.75 => (r, 0.0),
            _ => (0.0, 0.0),
        };
        let plate = glass::Plate::new(
            ui,
            Material::new(super::bar_parts::kind(island.material)),
            Backdrop::Window,
            r,
            Theme::Dark,
            scale,
        )?;
        plate.show_shadow(false)?;
        let size = (t::WIDTH, t::HEIGHT + more);
        plate.set_size(ui, size.0, size.1)?;
        plate.visual().SetOffset(Vector3 {
            X: 0.0,
            Y: -up,
            Z: 0.0,
        })?;
        holder.Children()?.InsertAtBottom(plate.visual())?;
        let backing = Backing::pinned(
            ui,
            s.themes.current.as_deref(),
            &plate,
            Place::Island,
            &[size],
            theme::dimmest(),
        )?;

        let shared = sample(&s, &pages, page);
        let accent = backing
            .look()
            .map(|l| super::bar_parts::colour(l.accent, 1.0));
        let cx = Context::over(ui, Theme::Dark, self.cx.direction, scale, accent)?;
        let mut tree = Tree::new();
        let layer = Layer::new(&cx, &mut tree)?;
        let root = tree.add(
            Kind::Overlay,
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        let made = Pages::make(&cx, &layer, &mut tree, root, &shared)?;
        tree.set_root(root);
        tree.layout(Size::new(t::WIDTH, t::HEIGHT), scale, self.cx.direction);
        tree.take_changed();
        let on = ui.compositor().CreateContainerVisual()?;
        on.SetSize(Vector2 {
            X: t::WIDTH,
            Y: t::HEIGHT,
        })?;
        holder.Children()?.InsertAtTop(&on)?;
        let mut scene = Scene::new(on);
        made.show(&tree, &mut scene)?;
        scene.settle(&tree)?;
        made.opened()?;

        let comes = Animated::new(ui.motion(), &holder.cast()?)?;
        let old = self.drawn.borrow_mut().take();
        // Another page comes in (`02` §5: entering content); a change of
        // the same one shows at once.
        if old.as_ref().is_some_and(|o| o.page != page) {
            comes.opacity(0.0, None)?;
            comes.opacity(1.0, Some(POP))?;
        }
        if let Some(old) = old {
            self.stage.content().Children()?.Remove(&old.holder)?;
        }
        *self.drawn.borrow_mut() = Some(Drawn {
            holder,
            _comes: comes,
            page,
            shared,
            _glass: plate,
            _backing: backing,
            _cx: cx,
            _tree: tree,
            _layer: layer,
            _scene: scene,
            _pages: made,
        });
        Ok(())
    }
}

/// Made-up data for the pages of `s`'s island, `page` in front.
fn sample(s: &Settings, pages: &[Page], page: Page) -> Rc<Shared> {
    let device = |id: &str, name: &str| audio::Device {
        id: id.to_owned(),
        name: tr(name).to_owned(),
        is_default: true,
    };
    let endpoint = |volume: u32, device: audio::Device| audio::Endpoint {
        available: true,
        volume,
        muted: false,
        id: device.id.clone(),
        name: device.name.clone(),
        devices: vec![device],
    };
    let app = |pid: u32, name: &str, volume: u32| audio::AppAudio {
        pid,
        pids: vec![pid],
        exe: String::new(),
        name: if name.is_empty() {
            String::new()
        } else {
            tr(name).to_owned()
        },
        is_system: name.is_empty(),
        active: true,
        volume,
        muted: false,
    };
    let accessory = |kind: accessories::Kind, name: &str, percent: u8| accessories::Device {
        id: name.to_owned(),
        name: tr(name).to_owned(),
        kind,
        percent: Some(percent),
        conflicting: false,
    };
    let todo = |text: &str, done: bool| Todo {
        text: tr(text).to_owned(),
        done,
    };
    let readings = overlay::sample_readings();
    let history = super::island_pages::system_values(&readings)
        .into_iter()
        .map(|(m, v)| (m, minute(v)))
        .collect::<Vec<(Metric, VecDeque<f64>)>>();
    Rc::new(Shared {
        sample: true,
        config: RefCell::new(s.island.clone()),
        current: Cell::new(pages.iter().position(|p| *p == page).unwrap_or(0)),
        pages: RefCell::new(pages.to_vec()),
        track: RefCell::new(Some(media::Track::sample(
            tr("Track name"),
            tr("Artist name"),
            tr("Music player"),
            Duration::from_secs(72),
            Duration::from_secs(214),
        ))),
        sound: RefCell::new(audio::State {
            output: endpoint(64, device("out", "Speakers")),
            input: endpoint(80, device("in", "Microphone")),
        }),
        apps: RefCell::new(vec![app(1, "", 40), app(2, "Music player", 64)]),
        accessories: RefCell::new(accessories::Snapshot {
            state: accessories::State::Ready,
            devices: vec![
                accessory(accessories::Kind::Headset, "Headset", 80),
                accessory(accessories::Kind::Mouse, "Mouse", 45),
                accessory(accessories::Kind::Keyboard, "Keyboard", 12),
            ],
        }),
        todos: RefCell::new(Some(Todos::from(vec![
            todo("Call the bank", false),
            todo("Review the new layout", false),
            todo("Post the video", true),
        ]))),
        timer: RefCell::new(Some(Timer::new(s.island.focus))),
        rows: RefCell::new(Some(overlay::sample_rows(s))),
        history: RefCell::new(history),
        area: Cell::new(Insets::all(0.0)),
        ..Shared::default()
    })
}

/// A minute of a reading that is `v` now, a second each: it goes up and
/// down a little.
fn minute(v: f64) -> VecDeque<f64> {
    let n = t::HISTORY as f64;
    (0..t::HISTORY)
        .map(|i| {
            let at = (n - 1.0 - i as f64) / n * WAVES * std::f64::consts::TAU;
            v * (1.0 - SWING * at.sin())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_is_where_it_opens_and_never_larger_than_the_stage() {
        let panel = (300.0, 200.0);
        // Joined to the top, in its middle.
        assert_eq!(
            place((600.0, 340.0), panel, 0.0, (0.5, 0.0)),
            ((150.0, 0.0), 1.0)
        );
        // From a pill at the bottom right, a gap from both edges.
        assert_eq!(
            place((600.0, 340.0), panel, 6.0, (1.0, 1.0)),
            ((294.0, 134.0), 1.0)
        );
        // On a stage too small for it, smaller, still from its side.
        let ((x, y), k) = place((240.0, 135.0), panel, 0.0, (0.5, 1.0));
        assert_eq!(k, 0.675);
        assert!((x - (240.0 - 300.0 * k) / 2.0).abs() < 0.01);
        assert!((y + 200.0 * k - 135.0).abs() < 0.01);
    }

    #[test]
    fn a_readings_minute_ends_at_what_it_is_now() {
        let q = minute(50.0);
        assert_eq!(q.len(), t::HISTORY);
        assert!((q[t::HISTORY - 1] - 50.0).abs() < 1e-9);
        assert!(q.iter().all(|v| (44.0 - 1e-9..=56.0 + 1e-9).contains(v)));
        assert!(q.iter().any(|v| *v > 55.0) && q.iter().any(|v| *v < 45.0));
    }
}
