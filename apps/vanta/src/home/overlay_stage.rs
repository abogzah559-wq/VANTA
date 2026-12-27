//! The overlay on a stage (`07` P9): a frame of a game drawn by code
//! ([`super::game_frame`]) and the overlay's own plate over it
//! ([`super::overlay::staged_sample`]), with sample readings, as the
//! settings have it. The Overlay page's stage shows it whole; a template's
//! card shows that template with three readings.
//!
//! The stage stands for a screen as wide as itself, so the plate is drawn
//! at its own size; a plate that would not fit gets a larger screen, and
//! is drawn smaller.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_core::overlay::{Metric, Template};
use vanta_core::settings::Settings;
use vanta_ui::layout::Size;
use vanta_ui::motion::Animated;
use vanta_ui::tokens::motion::POP;
use vanta_ui::widgets::stage::PreviewStage;
use vanta_ui::widgets::Context;
use windows::core::{Interface, Result};
use windows::UI::Composition::ContainerVisual;
use windows_numerics::{Vector2, Vector3};

use super::overlay::{self, Staged};

/// The screens a stage may stand for, as times its own width: the first
/// the plate fits.
const SCREENS: [f32; 6] = [1.0, 1.25, 1.5, 2.0, 3.0, 4.0];
/// How much of the screen, across and down, a plate may take there.
const ROOM: f32 = 0.96;
/// What a template's card shows.
const CARD: [Metric; 3] = [Metric::Fps, Metric::Cpu, Metric::Gpu];

/// What a stage shows (see the module). Cloning gives another handle.
#[derive(Clone)]
pub struct Shown(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    stage: PreviewStage,
    /// The template of a card; the settings' own without.
    card: Option<Template>,
    settings: RefCell<Settings>,
    drawn: RefCell<Option<Drawn>>,
}

struct Drawn {
    holder: ContainerVisual,
    _comes: Animated,
    /// Kept while it shows.
    plate: Option<Staged>,
    /// The template it shows.
    template: Template,
    /// The screen it stands for, as times the stage's width (tests).
    screen: f32,
}

impl Shown {
    /// `s`'s overlay on `stage`, with its `card`'s template when it is a
    /// card's.
    pub fn new(
        cx: &Rc<Context>,
        stage: &PreviewStage,
        card: Option<Template>,
        s: Settings,
    ) -> Result<Self> {
        let me = Self(Rc::new(Inner {
            cx: Rc::clone(cx),
            stage: stage.clone(),
            card,
            settings: RefCell::new(s),
            drawn: RefCell::default(),
        }));
        stage.paint(|dc, size: Size| super::game_frame::paint(dc, size))?;
        // The stage keeps this: it must not keep the stage.
        let weak: Weak<Inner> = Rc::downgrade(&me.0);
        stage.on_size(move |_| {
            if let Some(me) = weak.upgrade() {
                if let Err(e) = me.draw() {
                    crate::log::error("overlay page", &e);
                }
            }
        });
        Ok(me)
    }

    /// Shows `s`'s overlay; nothing is drawn again when it looks the same.
    pub fn show(&self, s: &Settings) -> Result<()> {
        {
            let old = self.0.settings.borrow();
            let same = old.overlay == s.overlay
                && old.themes == s.themes
                && old.thresholds == s.thresholds;
            if same {
                return Ok(());
            }
        }
        *self.0.settings.borrow_mut() = s.clone();
        self.0.draw()
    }

    /// The settings it shows (tests).
    pub fn settings(&self) -> Settings {
        self.0.settings.borrow().clone()
    }

    /// Whether a plate shows (tests).
    pub fn plated(&self) -> bool {
        self.0
            .drawn
            .borrow()
            .as_ref()
            .is_some_and(|d| d.plate.is_some())
    }

    /// The screen it stands for, as times its own width (tests).
    pub fn screen(&self) -> Option<f32> {
        self.0.drawn.borrow().as_ref().map(|d| d.screen)
    }
}

/// The first of [`SCREENS`] a plate of `size` fits on a stage of `stage`
/// (its width and height), the largest when none.
fn screen_for(size: (f32, f32), stage: (f32, f32)) -> f32 {
    SCREENS
        .into_iter()
        .find(|k| size.0 <= stage.0 * k * ROOM && size.1 <= stage.1 * k * ROOM)
        .unwrap_or(SCREENS[SCREENS.len() - 1])
}

impl Inner {
    /// The settings as this stage shows them.
    fn as_shown(&self) -> Settings {
        let mut s = self.settings.borrow().clone();
        if let Some(t) = self.card {
            let o = &mut s.overlay;
            o.template = t;
            o.place = t.fit(o.place);
            o.offset = [0, 0];
            o.scale = 100;
            o.metrics = CARD.to_vec();
        }
        s
    }

    fn draw(&self) -> Result<()> {
        let (w, h) = self.stage.size();
        if w <= 0.0 || h <= 0.0 {
            return Ok(());
        }
        let s = self.as_shown();
        let ui = &self.cx.ui;
        let screen = overlay::sample_size(ui, &s)?.map_or(1.0, |size| screen_for(size, (w, h)));
        let k = 1.0 / screen;
        let c = ui.compositor();
        let holder = c.CreateContainerVisual()?;
        holder.SetSize(Vector2 {
            X: w * screen,
            Y: h * screen,
        })?;
        holder.SetScale(Vector3 { X: k, Y: k, Z: 1.0 })?;
        self.stage.content().Children()?.InsertAtTop(&holder)?;
        let plate =
            overlay::staged_sample(ui, &holder, (w * screen, h * screen), self.cx.scale * k, &s)?;
        let comes = Animated::new(ui.motion(), &holder.cast()?)?;
        let old = self.drawn.borrow_mut().take();
        // Another template comes in (`02` §5: entering content); a change
        // of the same one shows at once.
        if old
            .as_ref()
            .is_some_and(|o| o.template != s.overlay.template)
        {
            comes.opacity(0.0, None)?;
            comes.opacity(1.0, Some(POP))?;
        }
        if let Some(old) = old {
            self.stage.content().Children()?.Remove(&old.holder)?;
        }
        *self.drawn.borrow_mut() = Some(Drawn {
            holder,
            _comes: comes,
            plate,
            template: s.overlay.template,
            screen,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plate_too_large_for_the_stage_gets_a_larger_screen() {
        let stage = (480.0, 270.0);
        assert_eq!(screen_for((300.0, 28.0), stage), 1.0);
        assert_eq!(screen_for((500.0, 28.0), stage), 1.25);
        // Fifteen readings, one a row.
        assert_eq!(screen_for((160.0, 330.0), stage), 1.5);
        assert_eq!(screen_for((1300.0, 28.0), stage), 3.0);
        assert_eq!(screen_for((9000.0, 28.0), stage), 4.0);
    }
}
