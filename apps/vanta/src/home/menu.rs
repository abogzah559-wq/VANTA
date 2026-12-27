//! The tray icon's menu and its hover card (`02` §9), in a hidden window of
//! their own.
//!
//! The menu: its header (the mark, "VANTA" and the status line), then Open
//! VANTA, the microphone while VANTA works on it (`06` M1: processed or
//! raw; it opens its page) and Quit, 280 DIP wide. The quick toggles and the
//! latest capture join it with their features (`01` §8: what does not work
//! is not shown). The card: "VANTA" over the same lines, by the icon.
//!
//! The window that owns them is never shown. It goes to the icon's screen
//! before the menu opens (the menu takes that screen's scale) and takes the
//! foreground then, as Windows asks of a tray icon's menu: the menu has the
//! keys, and closes when the user goes elsewhere. Closed otherwise, the
//! window that was in front has it again.

use std::cell::RefCell;
use std::rc::Rc;

use vanta_ui::access::Words;
use vanta_ui::icon::{fill, Icon, Outline};
use vanta_ui::layout::{Direction, Rect};
use vanta_ui::surface::Paint;
use vanta_ui::tokens::{Theme, TEXT_PRIMARY};
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::layer::Place;
use vanta_ui::widgets::menu::{Header, Item, Menu};
use vanta_ui::window::{give_foreground_back, Window, WindowOptions};
use windows::core::{Error, Result};
use windows::Win32::Foundation::{E_INVALIDARG, RECT};

use super::tokens::TRAY_MENU;
use crate::i18n::tr;

/// The mark (`assets/brand/eagle.svg`) and the side of its view box.
pub(super) const EAGLE: &str = include_str!("../../../../assets/brand/eagle.svg");
pub(super) const EAGLE_VIEW: f32 = 512.0;

/// What the menu's items do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Open,
    Microphone,
    /// Mutes the microphone, or no longer.
    Mute(bool),
    Quit,
}

const OPEN: u32 = 1;
const QUIT: u32 = 2;
const MICROPHONE: u32 = 3;
const MUTE: u32 = 4;

/// What VANTA does now, in the UI's language.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Says {
    pub line: String,
    /// What it does to the microphone, while it works on it.
    pub microphone: Option<String>,
    /// Whether the microphone is muted, while that is known.
    pub muted: Option<bool>,
}

impl Says {
    /// What the card says under VANTA's name.
    pub fn card(&self) -> String {
        // Muted, nobody hears it, whatever way it takes.
        let microphone = match self.muted {
            Some(true) => Some(tr("Microphone: muted")),
            _ => self.microphone.as_deref(),
        };
        match microphone {
            Some(microphone) => format!("{}\n{microphone}", self.line),
            None => self.line.clone(),
        }
    }
}

impl From<String> for Says {
    fn from(line: String) -> Self {
        Says {
            line,
            ..Says::default()
        }
    }
}

/// The menu and the card (see the module).
pub struct TrayMenu {
    window: Window,
    view: View,
    menu: Rc<RefCell<Option<Menu>>>,
    status: Rc<dyn Fn() -> Says>,
    /// What it said when the menu was made.
    said: Rc<RefCell<Says>>,
}

/// The mark, in `TEXT_PRIMARY` of the view's theme.
pub fn mark(colour: vanta_ui::tokens::Color) -> Result<Paint> {
    let eagle = Outline::from_svg(EAGLE).map_err(|e| Error::new(E_INVALIDARG, e))?;
    Ok(Box::new(move |dc, s| {
        fill(
            dc,
            &eagle,
            EAGLE_VIEW,
            (0.0, 0.0),
            s.Width.min(s.Height),
            colour,
        )
    }))
}

/// The names assistive technology gives the kinds of element.
pub fn words() -> Words {
    Words {
        switch: tr("toggle switch").to_owned(),
        alert: tr("alert").to_owned(),
        status: tr("status").to_owned(),
    }
}

impl TrayMenu {
    /// The menu and the card, in `theme` and `direction`, saying what
    /// `status` says in the UI's language when they are made (again on a
    /// change of language); `on_pick` is told what the user chose.
    pub fn new<S: Into<Says>>(
        ui: &Rc<Ui>,
        theme: Theme,
        direction: Direction,
        status: impl Fn() -> S + 'static,
        on_pick: impl Fn(Pick) + 'static,
    ) -> Result<Self> {
        let window = Window::new(
            ui,
            &WindowOptions {
                title: "VANTA",
                size: (1.0, 1.0),
                quiet: true,
                hidden: true,
                theme,
                ..WindowOptions::default()
            },
        )?;
        let slot: Rc<RefCell<Option<Menu>>> = Rc::default();
        let status: Rc<dyn Fn() -> Says> = Rc::new(move || status().into());
        let said: Rc<RefCell<Says>> = Rc::default();
        let on_pick: Rc<dyn Fn(Pick)> = Rc::new(on_pick);
        let build: Build = {
            let slot = Rc::clone(&slot);
            let status = Rc::clone(&status);
            let said = Rc::clone(&said);
            Rc::new(move |b| {
                let says = status();
                said.replace(says.clone());
                let header = Header {
                    mark: mark(b.cx().colour(TEXT_PRIMARY))?,
                    title: "VANTA".to_owned(),
                    line: says.line,
                };
                let mut items = vec![Item::action(OPEN, tr("Open VANTA"))];
                if let Some(microphone) = says.microphone {
                    items.push(Item::action(MICROPHONE, microphone).icon(Icon::AudioLines));
                }
                if let Some(muted) = says.muted {
                    items.push(Item::turning(
                        MUTE,
                        (Icon::Mic, tr("Mute the microphone")),
                        (Icon::MicOff, tr("Unmute the microphone")),
                        muted,
                    ));
                }
                items.push(Item::separator());
                items.push(Item::action(QUIT, tr("Quit")));
                let layer = b.layer().clone();
                let cx = Rc::clone(b.cx());
                let menu = Menu::with_header(&cx, &layer, b.tree(), "VANTA", header, items)?;
                menu.set_min_width(TRAY_MENU);
                menu.on_close(give_foreground_back);
                let on_pick = Rc::clone(&on_pick);
                menu.on_pick(move |picked| match picked.id {
                    OPEN => on_pick(Pick::Open),
                    MICROPHONE => on_pick(Pick::Microphone),
                    MUTE => on_pick(Pick::Mute(picked.checked == Some(true))),
                    QUIT => on_pick(Pick::Quit),
                    _ => {}
                });
                b.floating(menu.clone());
                *slot.borrow_mut() = Some(menu);
                Ok(())
            })
        };
        let view = View::new(ui, &window, theme, direction, words(), build)?;
        Ok(Self {
            window,
            view,
            menu: slot,
            status,
            said,
        })
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    pub fn menu(&self) -> Option<Menu> {
        self.menu.borrow().clone()
    }

    pub fn is_open(&self) -> bool {
        self.menu().is_some_and(|m| m.is_open())
    }

    /// Opens the menu at `(x, y)` on the screen (physical pixels): from the
    /// keyboard, its first item is current.
    pub fn open(&self, x: i32, y: i32, keyboard: bool) -> Result<()> {
        self.hide_card()?;
        // What VANTA does now, not when the menu was made.
        if *self.said.borrow() != (self.status)() {
            self.restyle(super::appearance::theme(), super::direction())?;
        }
        self.window.move_to(x, y);
        self.window.take_foreground();
        let Some(at) = self.window.from_screen(x, y) else {
            return Ok(());
        };
        if let Some(menu) = self.menu() {
            menu.open(&self.window, Place::At(at), keyboard);
        }
        Ok(())
    }

    /// The microphone was muted, or no longer, here or elsewhere: said by
    /// the menu while it is open.
    pub fn set_muted(&self, muted: bool) {
        let Some(menu) = self.menu() else {
            return;
        };
        if let Some(said) = &mut self.said.borrow_mut().muted {
            *said = muted;
        }
        if let Err(e) = menu.set_checked(MUTE, muted) {
            crate::log::error("tray", &e);
        }
    }

    pub fn close(&self) -> Result<()> {
        match self.menu() {
            Some(menu) => menu.close(),
            None => Ok(()),
        }
    }

    /// Shows the card by the icon, at `icon` on the screen (physical
    /// pixels); none while the menu is open.
    pub fn show_card(&self, icon: RECT) -> Result<()> {
        if self.is_open() {
            return Ok(());
        }
        self.window.move_to(icon.left, icon.top);
        let (Some(a), Some(b)) = (
            self.window.from_screen(icon.left, icon.top),
            self.window.from_screen(icon.right, icon.bottom),
        ) else {
            return Ok(());
        };
        let Some(tips) = self.view.tips() else {
            return Ok(());
        };
        let r = Rect::new(a.0, a.1, b.0 - a.0, b.1 - a.1);
        let says = (self.status)();
        tips.show_card(&self.window, r, "VANTA", &says.card())
    }

    pub fn hide_card(&self) -> Result<()> {
        match self.view.tips() {
            Some(tips) if tips.card_showing() => tips.hide_now(),
            _ => Ok(()),
        }
    }

    /// The card shows.
    pub fn card_showing(&self) -> bool {
        self.view.tips().is_some_and(|t| t.card_showing())
    }

    /// Built again for Windows' colours and the UI's language.
    pub fn restyle(&self, theme: Theme, direction: Direction) -> Result<()> {
        self.view.restyle(theme, direction, words())
    }
}
