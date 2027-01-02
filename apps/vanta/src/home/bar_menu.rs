//! An app's menu on the VANTA bar (`04` S1.5; `_dev/research/taskbar-parity.md`
//! rows 7–9, 26 and 27), as Windows 11's taskbar shows it on right-click:
//! the app's jump list ([`vanta_shell::jumplist`]: its pinned items, its
//! own groups, its recent or frequent items and its tasks, each group under
//! its heading), then the app's name (a new instance), Pin to taskbar or
//! Unpin from taskbar, Properties (Windows has it one menu further), End
//! task for an app that may be ended ([`vanta_shell::ending`]), and Close
//! window or Close all windows. When this Windows lacks what the jump lists are read through, the list hides
//! itself and the rest stays. The keys start on its first item.
//!
//! It opens over the app's button in its middle, its foot `ABOVE_BAR` over
//! the bar (under a bar at the screen's top, its head `ABOVE_BAR` under
//! it), in a hidden window of its own that takes the foreground (as
//! Windows' does: the menu has the keys, and closes when the user goes
//! elsewhere; closed otherwise, the window that was in front has it again).
//! It is in the bar's colours (Windows' mode).
//!
//! Shift+right-click gives the window's own menu instead (Restore, Move,
//! Size, Minimise, Maximise, Close), Windows' own, as Windows' taskbar
//! does, at the pointer.
//!
//! `#![allow(unsafe_code)]`: the window's own menu is Win32's.
#![allow(unsafe_code)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use vanta_shell::jumplist::{self, Entry, Group, Section, Target};
use vanta_ui::icon::Icon;
use vanta_ui::layout::{Direction, Rect};
use vanta_ui::tokens::Theme;
use vanta_ui::ui::Ui;
use vanta_ui::view::{Build, View};
use vanta_ui::widgets::layer::Place;
use vanta_ui::widgets::menu::{Item, Menu};
use vanta_ui::widgets::picture::Pixels;
use vanta_ui::window::{give_foreground_back, Window, WindowOptions};
use windows::core::Result;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnableMenuItem, GetSystemMenu, IsIconic, IsZoomed, PostMessageW, SetForegroundWindow,
    TrackPopupMenuEx, MF_BYCOMMAND, MF_ENABLED, MF_GRAYED, SC_CLOSE, SC_MAXIMIZE, SC_MINIMIZE,
    SC_MOVE, SC_RESTORE, SC_SIZE, TPM_BOTTOMALIGN, TPM_LAYOUTRTL, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTALIGN, TPM_RIGHTBUTTON, WM_SYSCOMMAND,
};

use crate::i18n::tr;

/// Windows 11's: how far over the taskbar's top edge its jump lists and
/// thumbnails end, DIPs (measured at 100 %: 13 pixels).
pub const ABOVE_BAR: f32 = 13.0;

/// Windows 11's app menu is this wide whatever its items say, DIPs
/// (measured at 100 %: 296 pixels, with "Pin" and with "Unpin").
pub const MENU_WIDTH: f32 = 296.0;

/// What the menu's items are known by.
pub const OPEN: u32 = 1;
pub const PIN: u32 = 2;
pub const CLOSE: u32 = 3;
pub const PROPERTIES: u32 = 4;
pub const END: u32 = 5;
/// A jump list item: this plus its place in the list.
pub const JUMP: u32 = 1000;

/// What the menu shows for an app.
pub struct App<'a> {
    pub name: &'a str,
    /// Its icon, as the bar draws it.
    pub icon: Option<Rc<Pixels>>,
    pub pinned: bool,
    /// How many windows it has.
    pub windows: usize,
    /// Its programs may be ended: File Explorer's is Windows' desktop too.
    pub ends: bool,
}

/// The items of `app`'s menu, its jump list `groups` first; and what each
/// jump list item opens, by its place (`JUMP` + it).
pub fn items(app: &App, groups: Vec<Group>) -> (Vec<Item>, Vec<Target>) {
    let mut items = Vec::new();
    let mut jump = Vec::new();
    for group in groups {
        items.push(Item::heading(match group.section {
            Section::Pinned => tr("Pinned").to_owned(),
            Section::Frequent => tr("Frequent").to_owned(),
            Section::Recent => tr("Recent").to_owned(),
            Section::Tasks => tr("Tasks").to_owned(),
            Section::Custom(name) => plain(&name).map_or(name, str::to_owned),
        }));
        for entry in group.entries {
            match entry {
                Entry::Item {
                    label,
                    target,
                    icon,
                } => {
                    let mut item = Item::action(JUMP + jump.len() as u32, label);
                    if let Some(i) = icon {
                        item = item.image(Rc::new(Pixels {
                            width: i.width,
                            height: i.height,
                            bgra: i.bgra,
                        }));
                    }
                    items.push(item);
                    jump.push(target);
                }
                Entry::Separator => items.push(Item::separator()),
            }
        }
    }
    if !items.is_empty() {
        items.push(Item::separator());
    }
    let mut open = Item::action(OPEN, app.name);
    if let Some(icon) = &app.icon {
        open = open.image(Rc::clone(icon));
    }
    items.push(open);
    items.push(if app.pinned {
        Item::action(PIN, tr("Unpin from taskbar")).icon(Icon::PinOff)
    } else {
        Item::action(PIN, tr("Pin to taskbar")).icon(Icon::Pin)
    });
    items.push(Item::action(PROPERTIES, tr("Properties")).icon(Icon::Wrench));
    if app.ends {
        items.push(Item::action(END, tr("End task")).icon(Icon::Ban));
    }
    match app.windows {
        0 => {}
        1 => items.push(Item::action(CLOSE, tr("Close window")).icon(Icon::X)),
        _ => items.push(Item::action(CLOSE, tr("Close all windows")).icon(Icon::X)),
    }
    (items, jump)
}

/// A heading an app wrote itself that says what Windows' own say, in
/// VANTA's language: some write "Recent" in English on every PC.
fn plain(name: &str) -> Option<&'static str> {
    ["Recent", "Frequent", "Tasks"]
        .into_iter()
        .find(|word| word.eq_ignore_ascii_case(name.trim()))
        .map(tr)
}

/// How long the menu waits for its jump list. It is usually there in a few
/// milliseconds; an entry on a network drive that does not answer can take
/// the shell half a minute.
const LIST_WAIT: Duration = Duration::from_millis(400);

/// The jump list of the app `id` with `windows`, as its menu shows it: none
/// when it is not there in [`LIST_WAIT`].
pub fn jump_list(id: &str, windows: &[isize]) -> Vec<Group> {
    let (tell, hear) = std::sync::mpsc::channel();
    let (id, windows) = (id.to_owned(), windows.to_vec());
    let started = std::thread::Builder::new()
        .name("vanta-jump-list".into())
        .spawn(move || {
            let _com = super::overview::icons::Com::new();
            let _ = tell.send(jumplist::for_app(&id, &windows));
        });
    if let Err(e) = started {
        crate::log::error("bar", &e);
    }
    hear.recv_timeout(LIST_WAIT).unwrap_or_default()
}

/// What a chosen item does, once the menu is given it.
type Picked = Rc<RefCell<Option<Rc<dyn Fn(u32)>>>>;

/// The hidden window the menu opens from (see the module).
pub struct AppMenu {
    window: Window,
    view: View,
    items: Rc<RefCell<Vec<Item>>>,
    name: Rc<RefCell<String>>,
    menu: Rc<RefCell<Option<Menu>>>,
    picked: Picked,
    /// What it opened over last.
    over: Cell<RECT>,
}

impl AppMenu {
    pub fn new(ui: &Rc<Ui>, theme: Theme, direction: Direction) -> Result<Self> {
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
        let items: Rc<RefCell<Vec<Item>>> = Rc::default();
        let name: Rc<RefCell<String>> = Rc::default();
        let slot: Rc<RefCell<Option<Menu>>> = Rc::default();
        let picked: Picked = Rc::default();
        let build: Build = {
            let (items, name, slot, picked) = (
                Rc::clone(&items),
                Rc::clone(&name),
                Rc::clone(&slot),
                Rc::clone(&picked),
            );
            Rc::new(move |b| {
                let list = items.borrow().clone();
                if list.is_empty() {
                    *slot.borrow_mut() = None;
                    return Ok(());
                }
                let layer = b.layer().clone();
                let cx = Rc::clone(b.cx());
                let menu = Menu::new(&cx, &layer, b.tree(), name.borrow().clone(), list)?;
                menu.set_min_width(MENU_WIDTH);
                menu.on_close(give_foreground_back);
                let picked = Rc::clone(&picked);
                menu.on_pick(move |p| {
                    let f = picked.borrow().clone();
                    if let Some(f) = f {
                        f(p.id);
                    }
                });
                b.floating(menu.clone());
                *slot.borrow_mut() = Some(menu);
                Ok(())
            })
        };
        let view = View::new(ui, &window, theme, direction, super::menu::words(), build)?;
        Ok(Self {
            window,
            view,
            items,
            name,
            menu: slot,
            picked,
            over: Cell::default(),
        })
    }

    pub fn window(&self) -> &Window {
        &self.window
    }

    pub fn menu(&self) -> Option<Menu> {
        self.menu.borrow().clone()
    }

    pub fn is_open(&self) -> bool {
        self.menu().is_some_and(|m| m.is_open())
    }

    /// Whether it is open over `button` (see [`AppMenu::open`]): what
    /// opened it closes it.
    pub fn is_over(&self, button: RECT) -> bool {
        self.is_open() && self.over.get() == button
    }

    /// `f` is told the id of an item of the open menu clicked with the
    /// right button, once it closed.
    pub fn on_context(&self, f: impl Fn(u32) + 'static) {
        if let Some(m) = self.menu() {
            m.on_context(f);
        }
    }

    /// Opens `items` (the menu of the app `name`) over `button` on the
    /// screen (physical pixels: its column, from `ABOVE_BAR` over the
    /// bar's top to the bar's foot, or from the top of a bar at the
    /// screen's top to `ABOVE_BAR` under it), in `theme` and `direction`; `picked`
    /// is told the id of what the user chose.
    pub fn open(
        &self,
        name: &str,
        items: Vec<Item>,
        button: RECT,
        theme: Theme,
        direction: Direction,
        picked: impl Fn(u32) + 'static,
    ) -> Result<()> {
        if let Some(m) = self.menu() {
            m.close()?;
        }
        *self.items.borrow_mut() = items;
        *self.name.borrow_mut() = name.to_owned();
        *self.picked.borrow_mut() = Some(Rc::new(picked));
        self.over.set(button);
        self.window.move_to(button.left, button.top);
        // Built again with these items, in the bar's colours.
        self.view.restyle(theme, direction, super::menu::words())?;
        self.window.take_foreground();
        let (Some(a), Some(b)) = (
            self.window.from_screen(button.left, button.top),
            self.window.from_screen(button.right, button.bottom),
        ) else {
            return Ok(());
        };
        // The layer leaves its own gap between the menu and the element.
        let gap = vanta_ui::widgets::layer::GAP;
        let h = (b.1 - a.1 - gap).max(0.0);
        let r = if super::bar::at_top() {
            Rect::new(a.0, a.1, b.0 - a.0, h)
        } else {
            Rect::new(a.0, a.1 + gap, b.0 - a.0, h)
        };
        if let Some(menu) = self.menu() {
            menu.open(&self.window, Place::Centred(r), true);
        }
        Ok(())
    }

    pub fn close(&self) -> Result<()> {
        match self.menu() {
            Some(m) => m.close(),
            None => Ok(()),
        }
    }

    /// Shows `target`'s own menu at `at` (screen pixels), Windows' own, and
    /// sends the window what the user chose (see the module).
    pub fn window_menu(&self, target: isize, at: (i32, i32), rtl: bool) {
        let _ = self.close();
        let Some(owner) = self.window.hwnd() else {
            return;
        };
        let target = HWND(target as *mut _);
        self.window.move_to(at.0, at.1);
        self.window.take_foreground();
        // SAFETY: plain calls on a live window's own menu; the command is
        // posted to it, as Windows' taskbar does.
        unsafe {
            let menu = GetSystemMenu(target, false);
            if menu.is_invalid() {
                return;
            }
            let (min, max) = (IsIconic(target).as_bool(), IsZoomed(target).as_bool());
            let state = |on: bool| if on { MF_ENABLED } else { MF_GRAYED };
            for (command, on) in [
                (SC_RESTORE, min || max),
                (SC_MOVE, !min && !max),
                (SC_SIZE, !min && !max),
                (SC_MINIMIZE, !min),
                (SC_MAXIMIZE, !max),
                (SC_CLOSE, true),
            ] {
                let _ = EnableMenuItem(menu, command, MF_BYCOMMAND | state(on));
            }
            let along = if rtl {
                TPM_RIGHTALIGN | TPM_LAYOUTRTL
            } else {
                TPM_LEFTALIGN
            };
            let chosen = TrackPopupMenuEx(
                menu,
                (TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | along).0,
                at.0,
                at.1,
                owner,
                None,
            );
            // Moved and sized with the keys, it has to have them.
            if [SC_MOVE, SC_SIZE].contains(&(chosen.0 as u32)) {
                let _ = SetForegroundWindow(target);
            }
            give_foreground_back();
            if chosen.0 != 0 {
                let _ = PostMessageW(
                    Some(target),
                    WM_SYSCOMMAND,
                    WPARAM(chosen.0 as usize),
                    LPARAM(0),
                );
            }
        }
    }
}

thread_local! {
    /// The bars' menu, made the first time it opens.
    static MENU: RefCell<Option<Rc<AppMenu>>> = const { RefCell::new(None) };
}

/// The bars' menu (see the module), made now if it was not.
pub fn shared(ui: &Rc<Ui>, theme: Theme, direction: Direction) -> Option<Rc<AppMenu>> {
    // Making its windows lets messages in: nothing is held meanwhile.
    current().or_else(|| match AppMenu::new(ui, theme, direction) {
        Ok(made) => {
            let made = Rc::new(made);
            MENU.with(|m| *m.borrow_mut() = Some(Rc::clone(&made)));
            Some(made)
        }
        Err(e) => {
            crate::log::error("bar", &e);
            None
        }
    })
}

/// The bars' menu, if it was made.
pub fn current() -> Option<Rc<AppMenu>> {
    MENU.with(|m| m.borrow().clone())
}

/// The bars went: their menu goes with them.
pub fn end() {
    if let Some(m) = MENU.with(|m| m.borrow_mut().take()) {
        let _ = m.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanta_ui::widgets::menu::What;

    fn labels(items: &[Item]) -> Vec<(What, String)> {
        items
            .iter()
            .map(|i| (i.what.clone(), i.label.clone()))
            .collect()
    }

    /// Rows 7–9 and 26: with no jump list, the app's name, Pin or Unpin,
    /// Properties, End task while it runs, and Close window(s) by how many
    /// it has.
    #[test]
    fn an_app_s_own_items_follow_windows_11() {
        let app = |pinned, windows| App {
            name: "Character Map",
            icon: None,
            pinned,
            windows,
            ends: windows == 1,
        };
        let (items, jump) = items(&app(false, 0), Vec::new());
        assert!(jump.is_empty());
        assert_eq!(
            labels(&items),
            [
                (What::Action, "Character Map".to_owned()),
                (What::Action, "Pin to taskbar".to_owned()),
                (What::Action, "Properties".to_owned()),
            ]
        );
        assert_eq!(items[1].icon, Some(Icon::Pin));
        let (items, _) = super::items(&app(true, 1), Vec::new());
        assert_eq!(items[1].label, "Unpin from taskbar");
        assert_eq!(items[1].icon, Some(Icon::PinOff));
        assert_eq!(
            (items[2].id, items[2].icon),
            (PROPERTIES, Some(Icon::Wrench))
        );
        assert_eq!(items[3].label, "End task");
        assert_eq!((items[3].id, items[3].icon), (END, Some(Icon::Ban)));
        assert_eq!(items[4].label, "Close window");
        assert_eq!(items[4].id, CLOSE);
        // One that may not be ended has no End task.
        let (items, _) = super::items(&app(true, 3), Vec::new());
        assert_eq!(items[3].label, "Close all windows");
    }

    /// An app's own "Recent" is in VANTA's language as Windows' is; what
    /// else it calls a group is its own.
    #[test]
    fn an_app_s_own_recent_is_in_vantas_language() {
        crate::i18n::set_language("ar");
        let group = |name: &str| Group {
            section: Section::Custom(name.to_owned()),
            entries: vec![Entry::Separator],
        };
        let app = App {
            name: "Some app",
            icon: None,
            pinned: true,
            windows: 0,
            ends: false,
        };
        let groups = ["Recent", "recent ", "Most visited"].map(group).to_vec();
        let (items, _) = items(&app, groups);
        let headings: Vec<&str> = (items.iter())
            .filter(|i| i.what == What::Heading)
            .map(|i| i.label.as_str())
            .collect();
        let recent = tr("Recent");
        crate::i18n::set_language("en");
        assert_ne!(recent, "Recent");
        assert_eq!(headings, [recent, recent, "Most visited"]);
    }

    /// A jump list goes first, each group under its heading, then a line,
    /// then the app's own items; its items are numbered from `JUMP` in
    /// order, with their pictures.
    #[test]
    fn a_jump_list_comes_first_under_its_headings() {
        let item = |label: &str, icon: bool| Entry::Item {
            label: label.to_owned(),
            target: Target::Item {
                id_list: vec![0, 0],
            },
            icon: icon.then(|| vanta_shell::icons::IconImage {
                width: 2,
                height: 2,
                bgra: vec![255; 16],
            }),
        };
        let groups = vec![
            Group {
                section: Section::Pinned,
                entries: vec![item("Desktop", true)],
            },
            Group {
                section: Section::Custom("Most visited".to_owned()),
                entries: vec![item("News", false), Entry::Separator, item("Mail", true)],
            },
            Group {
                section: Section::Tasks,
                entries: vec![item("New window", true)],
            },
        ];
        let app = App {
            name: "Browser",
            icon: None,
            pinned: true,
            windows: 2,
            ends: true,
        };
        let (items, jump) = items(&app, groups);
        assert_eq!(jump.len(), 4);
        let shape: Vec<(What, &str)> = items
            .iter()
            .map(|i| (i.what.clone(), i.label.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                (What::Heading, "Pinned"),
                (What::Action, "Desktop"),
                (What::Heading, "Most visited"),
                (What::Action, "News"),
                (What::Separator, ""),
                (What::Action, "Mail"),
                (What::Heading, "Tasks"),
                (What::Action, "New window"),
                (What::Separator, ""),
                (What::Action, "Browser"),
                (What::Action, "Unpin from taskbar"),
                (What::Action, "Properties"),
                (What::Action, "End task"),
                (What::Action, "Close all windows"),
            ]
        );
        let ids: Vec<u32> = items
            .iter()
            .filter(|i| i.what == What::Action && i.id >= JUMP)
            .map(|i| i.id)
            .collect();
        assert_eq!(ids, [JUMP, JUMP + 1, JUMP + 2, JUMP + 3]);
        assert!(items[1].image.is_some() && items[3].image.is_none());
    }
}
