//! A sheet a page of the settings window opens from one of its rows (the
//! credits, the self-test): asked for, the page is made again with it, and
//! once the page is there the sheet opens over the window; made again while
//! it stands (another theme, another language), it stands at once. Closed,
//! the keyboard goes back to the row that opened it. One the window was
//! closed with does not come back in the next window.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use vanta_ui::icon::Icon;
use vanta_ui::layout::{Align, Kind, NodeId, Props, Size, Stack};
use vanta_ui::text::Style;
use vanta_ui::tokens::{space, TEXT_PRIMARY};
use vanta_ui::view::Builder;
use vanta_ui::widgets::button::{Button, IconButton, Variant};
use vanta_ui::widgets::dialog::Sheet;
use vanta_ui::widgets::label::Label;
use vanta_ui::widgets::scroll::ScrollView;
use vanta_ui::widgets::Widget;
use vanta_ui::window::{WeakWindow, Window};
use windows::core::Result;

use crate::i18n::tr;

/// The sheet, as it was made last.
struct Paper {
    sheet: Sheet,
    close: NodeId,
    /// The row that opens it.
    from: NodeId,
}

#[derive(Default)]
struct State {
    /// It is asked for: whether it stands already.
    open: Option<bool>,
    /// The window it stood in last.
    window: Option<WeakWindow>,
    paper: Weak<Paper>,
    /// What hears that it was closed.
    closed: Option<Rc<dyn Fn()>>,
}

/// Whether `last`, the window a sheet or a dialog stood in, is another
/// than `now`: what stood in it went with it.
pub(super) fn another(last: Option<&WeakWindow>, now: &Window) -> bool {
    last.is_some_and(|w| w.upgrade().and_then(|w| w.hwnd()) != now.hwnd())
}

/// One sheet of a page's, for as long as the thread lives.
#[derive(Default)]
pub struct PageSheet(Rc<RefCell<State>>);

impl PageSheet {
    /// Asks for it: `page` is made again with it.
    pub fn open(&self, page: &'static str) {
        self.0.borrow_mut().open = Some(false);
        let Some(app) = super::App::running() else {
            return;
        };
        let Some(ui) = app.ui() else {
            return;
        };
        let again = move || {
            if let Some(s) = super::App::running().and_then(|app| app.settings()) {
                s.again(page);
            }
        };
        if let Err(e) = ui.after(std::time::Duration::ZERO, again) {
            crate::log::error("settings", &e);
        }
    }

    /// Whether it is asked for: the page makes it then.
    pub fn wanted(&self) -> bool {
        self.0.borrow().open.is_some()
    }

    /// Runs `f` each time it is closed (not when its page is made again
    /// under it).
    pub fn on_close(&self, f: impl Fn() + 'static) {
        self.0.borrow_mut().closed = Some(Rc::new(f));
    }

    /// Closes it.
    pub fn close(&self) {
        let paper = self.0.borrow().paper.upgrade();
        if let Some(Err(e)) = paper.map(|p| p.sheet.close()) {
            crate::log::error("settings", &e);
        }
    }

    /// Makes it, called `name`: `fill` puts what it holds in a column that
    /// scrolls, `foot` is the button at its foot, and `from` is the row
    /// that opens it.
    pub fn build(
        &self,
        b: &mut Builder,
        name: &str,
        from: NodeId,
        foot: Option<Button>,
        fill: impl FnOnce(&mut Builder, NodeId) -> Result<()>,
    ) -> Result<()> {
        let cx = Rc::clone(b.cx());
        let content = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[4])),
            Props {
                flex: 1.0,
                align: Some((Align::Stretch, Align::Stretch)),
                ..Props::default()
            },
        );
        let head = b.tree().add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
            Props::default(),
        );
        b.tree().append(content, head);
        let title = Label::new(&cx, b.tree(), name, Style::TITLE, TEXT_PRIMARY).heading();
        b.tree().set_props(title.node(), Props::flex(1.0));
        b.tree().append(head, title.node());
        b.still(title);
        let close = IconButton::new(&cx, b.tree(), Icon::X, tr("Close"), Variant::Ghost)?;
        b.tree().append(head, close.node());

        let body = b.tree().add(
            Kind::Stack(Stack::column().gap(space::SCALE[4])),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                ..Props::default()
            },
        );
        fill(b, body)?;
        let scroll = ScrollView::new(&cx, b.tree(), body, name)?;
        b.tree().set_props(scroll.node(), Props::flex(1.0));
        b.tree().append(content, scroll.node());
        if let Some(foot) = &foot {
            let line = b.tree().add(
                Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
                Props {
                    align: Some((Align::End, Align::Start)),
                    min: Size::new(0.0, 0.0),
                    ..Props::default()
                },
            );
            b.tree().append(content, line);
            b.tree().append(line, foot.node());
        }
        let sheet = Sheet::new(&cx, &b.layer().clone(), b.tree(), content, name)?;
        b.floating(sheet.clone());
        let s = sheet.clone();
        close.on_invoke(move || {
            if let Err(e) = s.close() {
                crate::log::error("settings", &e);
            }
        });
        let state = Rc::clone(&self.0);
        sheet.on_close(move || {
            let closed = {
                let mut s = state.borrow_mut();
                s.open = None;
                s.closed.clone()
            };
            if let Some(f) = closed {
                f();
            }
        });
        let close_node = close.node();
        b.live(close);
        b.live(scroll);
        if let Some(foot) = foot {
            b.live(foot);
        }
        let paper = Rc::new(Paper {
            sheet,
            close: close_node,
            from,
        });
        self.0.borrow_mut().paper = Rc::downgrade(&paper);
        b.keep(paper);
        Ok(())
    }

    /// The page was made: it opens when it is asked for, at once when it
    /// stood.
    pub fn wire(&self, window: &Window) {
        let (paper, stood) = {
            let mut s = self.0.borrow_mut();
            let left = s.open == Some(true) && another(s.window.as_ref(), window);
            s.window = Some(window.downgrade());
            if left {
                s.open = None;
                let closed = s.closed.clone();
                drop(s);
                if let Some(f) = closed {
                    f();
                }
                return;
            }
            let Some(stands) = s.open.as_mut() else {
                return;
            };
            let stood = std::mem::replace(stands, true);
            (s.paper.upgrade(), stood)
        };
        let Some(p) = paper else {
            return;
        };
        // What opened it is another node now: the sheet gives the keyboard
        // back to what has it as it opens.
        window.focus(Some(p.from), None);
        if stood {
            p.sheet.open_still(window, Some(p.close));
        } else {
            p.sheet.open(window, Some(p.close), false);
        }
    }
}
