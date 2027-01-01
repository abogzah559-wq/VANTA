//! The island on a stage (`07` P9): a frame of a game drawn by code
//! ([`super::game_frame`]) and the island's open panel hanging from the
//! top of it, the page it opens on in front. The page is the panel's own
//! ([`super::island_pages`]), drawn with made-up data
//! ([`Shared::sample`]): nothing is read from the PC or from Discord, and
//! it takes no input.
//!
//! The stage stands for a screen as wide as itself, as the overlay's
//! ([`super::overlay_stage`]).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use vanta_core::island::{Page, Size as IslandSize};
use vanta_core::settings::Settings;
use vanta_shell::icons::IconImage;
use vanta_shell::media;
use vanta_ui::glass::{self, Backdrop, Material};
use vanta_ui::layout::{Align, Insets, Kind, Props, Size, Tree};
use vanta_ui::motion::Animated;
use vanta_ui::scene::Scene;
use vanta_ui::tokens::motion::POP;
use vanta_ui::tokens::Theme;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::{Context, Widget};
use windows::core::{Interface, Result};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::island::Shared;
use super::island_pages::{self as pages, Front, Pages};
use super::island_parts as parts;
use super::island_tint::{Field, Tint};
use super::island_words::{self as words, tr};
use super::theme::{self, Backing, Place};
use super::tokens::island as t;
use crate::discord::call::{Call, Can, Person};
use crate::discord::client::{Seen, Status};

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
    _tint: Tint,
    _backing: Rc<Backing>,
    _cx: Rc<Context>,
    _tree: Tree,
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
            if old.island == s.island && old.themes == s.themes {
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

    /// The pages its tabs stand for (tests).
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

/// How large the panel is drawn in a stage of `stage` (DIPs) when it is
/// `size`, with room for its curves beside it and some under it: the
/// largest fills the stage, so each size looks its own.
fn drawn_at(stage: (f32, f32), size: IslandSize) -> f32 {
    let most = IslandSize::Large.factor();
    let wide = stage.0 / most / (t::WIDTH + 2.0 * (t::EAR + t::MARGIN));
    let high = stage.1 / most / (t::TALLEST + t::MARGIN);
    size.factor() * wide.min(high).clamp(0.1, 1.0)
}

impl Inner {
    fn draw(&self) -> Result<()> {
        let (w, h) = self.stage.size();
        if w <= 0.0 || h <= 0.0 {
            return Ok(());
        }
        let s = self.settings.borrow().clone();
        let island = &s.island;
        words::set(island.language);
        let shown = island.shown();
        let page = self
            .page
            .get()
            .filter(|p| shown.contains(p))
            .unwrap_or_else(|| island.opens_on());
        let front = Front::Page(shown.iter().position(|p| *p == page).unwrap_or(0));
        let shared = sample(&s, &shown, front);

        let size = (t::WIDTH, pages::height(&shared, front));
        let k = drawn_at((w, h), island.size);
        let scale = self.cx.scale * k;
        let ui = &self.cx.ui;
        let c = ui.compositor();
        let holder = c.CreateContainerVisual()?;
        // On whole pixels: its curves stand against its sides.
        let x = ((w - size.0 * k) / 2.0 * self.cx.scale).round() / self.cx.scale;
        holder.SetOffset(Vector3 {
            X: x,
            Y: 0.0,
            Z: 0.0,
        })?;
        holder.SetSize(Vector2 {
            X: size.0,
            Y: size.1,
        })?;
        holder.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
        self.stage.content().Children()?.InsertAtTop(&holder)?;

        // It runs past the stage's top by its corners, as the island's own
        // runs past the screen's.
        let run = t::RADIUS;
        let plate = glass::Plate::new(
            ui,
            Material::new(super::bar_parts::kind(island.glass)),
            Backdrop::Window,
            t::RADIUS,
            Theme::Dark,
            scale,
        )?;
        plate.show_shadow(false)?;
        plate.show_frame(ui, glass::contrast_theme().is_some())?;
        let whole = (size.0, size.1 + run);
        plate.set_size(ui, whole.0, whole.1)?;
        plate.visual().SetOffset(Vector3 {
            X: 0.0,
            Y: -run,
            Z: 0.0,
        })?;
        holder.Children()?.InsertAtBottom(plate.visual())?;
        let backing = Backing::pinned(
            ui,
            s.themes.current.as_deref(),
            &plate,
            Place::Island,
            &[whole],
            theme::dimmest(),
        )?;
        let themed = backing.look();
        plate.set_ears(ui, themed.is_none().then_some((t::EAR, run)))?;
        let tint = Tint::new(ui, plate.backing(), words::is_arabic())?;
        let field = match themed {
            Some(_) => Field::Nothing,
            None => shared.field(front),
        };
        tint.set(field)?;
        tint.show(field != Field::Nothing, true)?;

        let accent = themed.map(|l| super::bar_parts::colour(l.accent, 1.0));
        let cx = Context::over(ui, Theme::Dark, words::direction(), scale, accent)?;
        let mut tree = Tree::new();
        let root = tree.add(
            Kind::Overlay,
            Props::aligned(Align::Stretch, Align::Stretch),
        );
        let made = Pages::make(&cx, &mut tree, root, &shared)?;
        tree.set_root(root);
        tree.layout(Size::new(size.0, size.1), scale, words::direction());
        tree.take_changed();
        let on = c.CreateContainerVisual()?;
        on.SetSize(Vector2 {
            X: size.0,
            Y: size.1,
        })?;
        holder.Children()?.InsertAtTop(&on)?;
        let mut scene = Scene::new(on);
        made.show(&tree, &mut scene)?;
        scene.settle(&tree)?;
        made.opened(front)?;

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
            _tint: tint,
            _backing: backing,
            _cx: cx,
            _tree: tree,
            _scene: scene,
            _pages: made,
        });
        Ok(())
    }
}

/// Made-up data for the pages of `s`'s island, `front` in front.
pub fn sample(s: &Settings, shown: &[Page], front: Front) -> Rc<Shared> {
    let current = match front {
        Front::Page(n) => n,
        Front::Message => 0,
    };
    Rc::new(Shared {
        sample: true,
        config: RefCell::new(s.island.clone()),
        current: Cell::new(current),
        pages: RefCell::new(shown.to_vec()),
        track: RefCell::new(Some(media::Track::sample(
            tr("Track name"),
            tr("Artist name"),
            "",
            Duration::from_secs(72),
            Duration::from_secs(214),
        ))),
        art: RefCell::new(Some(parts::image(&artwork()))),
        discord: RefCell::new(Seen {
            status: Status::Connected,
            can: Can {
                hear_call: true,
                press: true,
                messages: true,
            },
            call: Some(call()),
            ..Seen::default()
        }),
        area: Cell::new(Insets::all(0.0)),
        ..Shared::default()
    })
}

/// A call of three, the second of whom speaks, ten minutes old.
fn call() -> Call {
    let person = |name: &str, speaking: bool, muted: bool| Person {
        id: String::new(),
        name: tr(name).to_owned(),
        picture: None,
        muted,
        deafened: false,
        speaking,
    };
    Call::sample(
        vec![
            person("Noor", false, false),
            person("Sam", true, false),
            person("Lee", false, true),
        ],
        Instant::now().checked_sub(Duration::from_secs(607)),
    )
}

/// An artwork drawn by code: dusk over a hill.
fn artwork() -> IconImage {
    const SIDE: u32 = 96;
    let mut bgra = Vec::with_capacity((SIDE * SIDE * 4) as usize);
    let mix = |a: [f32; 3], b: [f32; 3], k: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let (u, v) = (x as f32 / SIDE as f32, y as f32 / SIDE as f32);
            let mut c = mix([0.28, 0.20, 0.52], [0.96, 0.52, 0.34], v);
            let sun = ((u - 0.64).powi(2) + (v - 0.48).powi(2)).sqrt();
            c = mix(
                c,
                [1.0, 0.86, 0.62],
                (1.0 - (sun - 0.15) * 40.0).clamp(0.0, 1.0),
            );
            let hill = 0.72 + 0.10 * (u * 5.0).sin();
            c = mix(c, [0.16, 0.11, 0.26], ((v - hill) * 60.0).clamp(0.0, 1.0));
            let byte = |v: f32| (v * 255.0).round() as u8;
            bgra.extend([byte(c[2]), byte(c[1]), byte(c[0]), 255]);
        }
    }
    IconImage {
        width: SIDE,
        height: SIDE,
        bgra,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_is_never_larger_than_its_stage() {
        // On a stage with room for it, as large as it is.
        // Each size its own, the largest no larger than it is.
        let of = |stage| {
            [IslandSize::Small, IslandSize::Medium, IslandSize::Large].map(|s| drawn_at(stage, s))
        };
        assert_eq!(of((900.0, 400.0)), [0.8, 1.0, 1.2]);
        let [small, medium, large] = of((400.0, 225.0));
        assert!(small < medium && medium < large);
        assert!(large * (t::WIDTH + 2.0 * t::EAR) < 400.0 && large * t::TALLEST < 225.0);
    }
}
