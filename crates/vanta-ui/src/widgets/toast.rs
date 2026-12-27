//! Toasts (`02` §7, §9), in a window of their own ([`crate::popup`]): a
//! stack at the end of the foot of the work area of their window's monitor
//! (above the taskbar), 16 DIP in, the newest at the foot. It stays there
//! when its window moves. If that window cannot be made, the stack is at
//! the window's bottom end corner, in its [`Layer`] under its popups. Each is 360 DIP wide, Frosted, with an
//! icon (in its tone's colour, as Windows' info bars colour theirs), a
//! title and one line, and may have an action and a progress bar; a
//! critical one has a `danger` bar along its leading edge and icon. One of
//! a video or a picture shows it in the icon's place. With more than one
//! action they share a row under the words, as in Windows' notifications.
//!
//! A new one comes in from below (`m.pop`) and those over it move up
//! (`m.move`). It goes after Windows' time for notifications
//! (`SPI_GETMESSAGEDURATION`), or the longer time its message asks for
//! ([`Message::lasts`]), counted from when it is on the screen, not while
//! the pointer is on it; a critical one stays until it is dismissed. Dragged towards the end edge more than
//! a third of its width, it is dismissed; let go sooner, it springs back.
//! At most three show: a fourth dismisses the oldest.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::UI::WindowsAndMessaging::{
    SystemParametersInfoW, SPI_GETMESSAGEDURATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::Vector2;

use super::button::{Button, Variant};
use super::layer::Layer;
use super::picture::{draw_pixels_round, Pixels};
use super::progress::ProgressBar;
use super::status::Tone;
use super::{line, v2, v3, Access, Context, Drawing, Handler, Look, Role, Widget};
use crate::glass::{Backdrop, Kind as GlassKind, Material, Plate as GlassPlate};
use crate::icon::{draw, Icon};
use crate::input::{Cursor, Event, Interactive};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, MOVE};
use crate::popup::{self, Band, Pass, PopupWindow};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::icon::BOX;
use crate::tokens::widget::{TOAST, TOASTS, TOAST_ACTIONS, TOAST_BAR, TOAST_PAD, TOAST_PICTURE};
use crate::tokens::{radius, space, status, DANGER, TEXT_PRIMARY, TEXT_SECONDARY};
use crate::ui::tell;
use crate::window::Window;

/// A toast's content.
#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub icon: Icon,
    pub title: String,
    /// One line, a full sentence.
    pub line: String,
    /// Its action's label.
    pub action: Option<String>,
    /// The labels of its other actions, after that one.
    pub others: Vec<String>,
    /// Shown in the place of its icon.
    pub picture: Option<Rc<Pixels>>,
    /// A share done, 0 to 1.
    pub progress: Option<f64>,
    /// It needs attention: a `danger` bar, and it stays.
    pub critical: bool,
    /// Its icon's colour (`text.primary` when neutral).
    pub tone: Tone,
    /// It shows at least this long ([`Message::lasts`]).
    pub lasts: Option<Duration>,
}

impl Message {
    pub fn new(icon: Icon, title: impl Into<String>, line: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            line: line.into(),
            action: None,
            others: Vec::new(),
            picture: None,
            progress: None,
            critical: false,
            tone: Tone::Neutral,
            lasts: None,
        }
    }

    /// It shows at least `time`, longer when Windows' time for
    /// notifications is: an Undo that lasts so long (`04` S7).
    pub fn lasts(self, time: Duration) -> Self {
        Self {
            lasts: Some(time),
            ..self
        }
    }

    /// Its icon in `tone`'s colour: what it says went well (ok), is
    /// going on (info) or needs care (warn).
    pub fn tone(self, tone: Tone) -> Self {
        Self { tone, ..self }
    }

    pub fn action(self, label: impl Into<String>) -> Self {
        Self {
            action: Some(label.into()),
            ..self
        }
    }

    /// Another action, after the first: at most `TOAST_ACTIONS` in all.
    pub fn or(mut self, label: impl Into<String>) -> Self {
        self.others.push(label.into());
        self
    }

    pub fn picture(self, picture: Option<Rc<Pixels>>) -> Self {
        Self { picture, ..self }
    }

    pub fn progress(self, share: f64) -> Self {
        Self {
            progress: Some(share),
            ..self
        }
    }

    pub fn critical(self) -> Self {
        Self {
            critical: true,
            ..self
        }
    }
}

/// How long a toast shows: Windows' time for notifications.
fn shows_for() -> Duration {
    let mut seconds = 5u32;
    // SAFETY: the system writes one u32 into `seconds`.
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETMESSAGEDURATION,
            0,
            Some((&mut seconds as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    if read.is_err() || seconds == 0 {
        seconds = 5;
    }
    Duration::from_secs(u64::from(seconds))
}

/// The stack of toasts (see the module). Cloning gives another handle to
/// the same one.
#[derive(Clone)]
pub struct Toaster(Rc<Inner>);

struct Slot {
    node: NodeId,
    /// The row and the progress bar under it.
    inside: NodeId,
    /// The words and the action.
    row: NodeId,
    text: NodeId,
    /// Its action, when it is the only one.
    action: Button,
    /// All of them, in a row of their own, when there are more.
    foot: NodeId,
    actions: Vec<Button>,
    progress: ProgressBar,
    /// Its id and content while it shows.
    message: RefCell<Option<(u64, Message)>>,
    /// Placed by the scene; `body` in it moves (entering, leaving, swiped,
    /// following its place).
    root: ContainerVisual,
    body: ContainerVisual,
    moves: Animated,
    shown: RefCell<Option<SlotShown>>,
    /// Its frame at the last layout, while it showed.
    frame: Cell<Option<Rect>>,
    hovered: Cell<bool>,
    /// How far it is dragged sideways.
    dragged: Cell<f32>,
    /// Tells a timer or a leaving that still holds from an overtaken one.
    generation: Cell<u64>,
    leaving: Cell<bool>,
}

impl Slot {
    /// The buttons of the actions it has now.
    fn buttons(&self) -> Vec<&Button> {
        let message = self.message.borrow();
        let Some((_, m)) = message.as_ref() else {
            return Vec::new();
        };
        match (m.action.is_some(), m.others.len()) {
            (false, _) => Vec::new(),
            (true, 0) => vec![&self.action],
            (true, n) => self.actions.iter().take(n + 1).collect(),
        }
    }
}

struct SlotShown {
    plate: GlassPlate,
    bar: SpriteVisual,
    drawing: Drawing,
}

/// A toast's words with, or without, the action after them.
fn across(action: bool) -> Kind {
    let gap = if action { space::SCALE[3] } else { 0.0 };
    Kind::Stack(Stack::row().gap(gap).align(Align::Center))
}

/// Its row with, or without, the progress bar or the actions under it: no
/// room is left for what does not show, so its foot is as deep as its head.
fn down(more: bool) -> Kind {
    let gap = if more { space::SCALE[3] } else { 0.0 };
    Kind::Stack(Stack::column().gap(gap).align(Align::Stretch))
}

struct Inner {
    me: Weak<Inner>,
    cx: Rc<Context>,
    layer: Layer,
    holder: NodeId,
    column: NodeId,
    slots: Vec<Slot>,
    /// The slots that show, oldest first.
    order: RefCell<Vec<usize>>,
    next: Cell<u64>,
    acted: Handler<u64>,
    chosen: Handler<(u64, usize)>,
    dismissed: Handler<u64>,
    /// Holds the column's visual (shown apart): in its own window, or in
    /// the layer's visual until it has one or if it cannot.
    apart: ContainerVisual,
    /// Its own window, made when it first hears from its window.
    float: RefCell<Option<PopupWindow>>,
    /// Its window, as its input first said.
    window: RefCell<Option<Window>>,
}

impl Toaster {
    /// The stack, under every popup of `layer`.
    pub fn new(cx: &Rc<Context>, layer: &Layer, tree: &mut Tree) -> Result<Self> {
        let column = tree.add(
            Kind::Stack(Stack {
                gap: space::SCALE[2],
                ..Stack::column().align(Align::End)
            }),
            Props::default(),
        );
        let holder = tree.add(
            Kind::Padding(Insets::all(space::SCALE[4])),
            Props::aligned(Align::End, Align::End),
        );
        tree.append(holder, column);
        tree.insert(layer.node(), 0, holder);
        let c = cx.ui.compositor();
        let mut slots = Vec::new();
        for _ in 0..TOASTS {
            let text = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::flex(1.0));
            let action = Button::new(cx, tree, "", Variant::Secondary)?;
            let row = tree.add(across(false), Props::default());
            tree.append(row, text);
            tree.append(row, action.node());
            let progress = ProgressBar::new(cx, tree, "", Some(0.0))?;
            let inside = tree.add(down(false), Props::default());
            tree.append(inside, row);
            tree.append(inside, progress.node());
            let foot = tree.add(
                Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Stretch)),
                Props::default(),
            );
            tree.append(inside, foot);
            let actions = (0..TOAST_ACTIONS)
                .map(|_| Button::new(cx, tree, "", Variant::Secondary))
                .collect::<Result<Vec<_>>>()?;
            for a in &actions {
                tree.append(foot, a.node());
            }
            let node = tree.add(
                Kind::Padding(Insets::all(TOAST_PAD)),
                Props {
                    max: Size::ZERO,
                    ..Props::default()
                },
            );
            tree.append(node, inside);
            tree.append(column, node);
            let root = c.CreateContainerVisual()?;
            root.SetIsVisible(false)?;
            let body = c.CreateContainerVisual()?;
            body.SetRelativeSizeAdjustment(v2(1.0, 1.0))?;
            root.Children()?.InsertAtTop(&body)?;
            let moves = Animated::new(cx.motion(), &body.cast()?)?;
            slots.push(Slot {
                node,
                inside,
                row,
                text,
                action,
                foot,
                actions,
                progress,
                message: RefCell::default(),
                root,
                body,
                moves,
                shown: RefCell::default(),
                frame: Cell::new(None),
                hovered: Cell::new(false),
                dragged: Cell::new(0.0),
                generation: Cell::new(0),
                leaving: Cell::new(false),
            });
        }
        let apart = c.CreateContainerVisual()?;
        let inner = Rc::new_cyclic(|me| Inner {
            me: Weak::clone(me),
            cx: Rc::clone(cx),
            layer: layer.clone(),
            holder,
            column,
            slots,
            order: RefCell::default(),
            next: Cell::new(1),
            acted: Handler::default(),
            chosen: Handler::default(),
            dismissed: Handler::default(),
            apart,
            float: RefCell::default(),
            window: RefCell::default(),
        });
        for (i, slot) in inner.slots.iter().enumerate() {
            let weak = Weak::clone(&inner.me);
            tree.set_kind(
                slot.text,
                Kind::Leaf(Leaf::Measured(Rc::new(move |space| {
                    weak.upgrade()
                        .map_or(Size::ZERO, |me| me.measure(i, space.w))
                }))),
            );
            let weak = Weak::clone(&inner.me);
            slot.action.on_invoke(move || {
                if let Some(me) = weak.upgrade() {
                    me.act(i, 0);
                }
            });
            for (k, button) in slot.actions.iter().enumerate() {
                let weak = Weak::clone(&inner.me);
                button.on_invoke(move || {
                    if let Some(me) = weak.upgrade() {
                        me.act(i, k);
                    }
                });
            }
            inner.fit(tree, i);
        }
        Ok(Self(inner))
    }

    /// Takes its own window now, owned by `window`, as it does when it
    /// first hears from it: for a window that is never shown, and so hears
    /// nothing (the app's toasts outside the settings window).
    pub fn take_window(&self, window: &Window) {
        self.0.float(window);
    }

    /// Its own window is left out of recordings and screenshots, or not
    /// ([`Toaster::take_window`]).
    pub fn leave_out_of_captures(&self, on: bool) {
        if let Some(f) = self.0.float.borrow().as_ref() {
            f.leave_out_of_captures(on);
        }
    }

    /// Shows `message` at the foot of the stack: its id.
    pub fn push(&self, message: Message) -> u64 {
        self.0.push(message)
    }

    /// Changes the progress of toast `id`.
    pub fn set_progress(&self, id: u64, share: f64) -> Result<()> {
        let me = &self.0;
        if let Some(i) = me.slot_of(id) {
            if let Some((_, m)) = me.slots[i].message.borrow_mut().as_mut() {
                m.progress = Some(share);
            }
            me.slots[i].progress.set_value(Some(share))?;
        }
        Ok(())
    }

    /// Dismisses toast `id`.
    pub fn dismiss(&self, id: u64) -> Result<()> {
        match self.0.slot_of(id) {
            Some(i) => self.0.dismiss(i, None),
            None => Ok(()),
        }
    }

    /// The ids of the toasts that show, oldest first.
    pub fn showing(&self) -> Vec<u64> {
        let me = &self.0;
        me.order
            .borrow()
            .iter()
            .filter_map(|&i| me.slots[i].message.borrow().as_ref().map(|(id, _)| *id))
            .collect()
    }

    /// What toast `id` says (tests).
    pub fn message(&self, id: u64) -> Option<Message> {
        let i = self.0.slot_of(id)?;
        let message = self.0.slots[i].message.borrow();
        message.as_ref().map(|(_, m)| m.clone())
    }

    /// The window the toasts are drawn in, once there is one (tests).
    pub fn hwnd(&self) -> Option<HWND> {
        self.0.float.borrow().as_ref()?.hwnd()
    }

    /// `f` is called with a toast's id when its action is chosen (it is
    /// dismissed then).
    pub fn on_action(&self, f: impl Fn(u64) + 'static) {
        self.0.acted.set(f);
    }

    /// `f` is called with a toast's id and the place of the one of its
    /// actions that is chosen, the first too (it is dismissed then).
    pub fn on_choice(&self, f: impl Fn(u64, usize) + 'static) {
        self.0.chosen.set(move |(id, k)| f(id, k));
    }

    /// Chooses toast `id`'s action, as pressing it does (tests).
    pub fn act(&self, id: u64) {
        self.choose(id, 0);
    }

    /// Chooses one of its actions, by its place.
    pub fn choose(&self, id: u64, k: usize) {
        if let Some(i) = self.0.slot_of(id) {
            self.0.act(i, k);
        }
    }

    /// `f` is called with a toast's id when it goes, however it does.
    pub fn on_dismiss(&self, f: impl Fn(u64) + 'static) {
        self.0.dismissed.set(f);
    }

    /// Toast `id`'s node (its plate).
    pub fn node_of(&self, id: u64) -> Option<NodeId> {
        self.0.slot_of(id).map(|i| self.0.slots[i].node)
    }

    /// Toast `id`'s action button.
    pub fn action_of(&self, id: u64) -> Option<&Button> {
        self.actions_of(id).into_iter().next()
    }

    /// How far toast `id` stands from its place (dragged), or is on its way
    /// to.
    pub fn moved(&self, id: u64) -> Option<(f32, f32)> {
        let slot = &self.0.slots[self.0.slot_of(id)?];
        let at = slot.moves.target(crate::motion::Prop::Offset);
        Some((at[0], at[1]))
    }

    /// Toast `id`'s action buttons that show.
    pub fn actions_of(&self, id: u64) -> Vec<&Button> {
        let slot = self.0.slot_of(id).map(|i| &self.0.slots[i]);
        slot.map(Slot::buttons).unwrap_or_default()
    }
}

impl Inner {
    fn slot_of(&self, id: u64) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| s.message.borrow().as_ref().is_some_and(|(k, _)| *k == id))
    }

    fn rtl(&self) -> bool {
        self.cx.rtl()
    }

    /// Sizes slot `i`'s parts to what it shows: nothing when it is free.
    fn fit(&self, tree: &mut Tree, i: usize) {
        let slot = &self.slots[i];
        let message = slot.message.borrow();
        let (used, actions, progress) = match message.as_ref() {
            Some((_, m)) => (
                true,
                usize::from(m.action.is_some()) + m.others.len(),
                m.progress.is_some(),
            ),
            None => (false, 0, false),
        };
        let action = actions == 1;
        let gone = Props {
            max: Size::ZERO,
            ..Props::default()
        };
        tree.set_props(
            slot.node,
            if used {
                Props {
                    min: Size::new(TOAST, 0.0),
                    max: Size::new(TOAST, f32::INFINITY),
                    ..Props::default()
                }
            } else {
                gone
            },
        );
        let props = tree.props(slot.text);
        tree.set_props(slot.text, props);
        tree.set_kind(slot.row, across(action));
        tree.set_kind(slot.inside, down(progress || actions > 1));
        for (k, button) in slot.actions.iter().enumerate() {
            // They share the row's width; one that is not there takes no
            // gap either.
            let node = button.node();
            let here = actions > 1 && k < actions;
            match tree.parent(node) {
                None if here => tree.append(slot.foot, node),
                Some(_) if !here => tree.detach(node),
                _ => {}
            }
            tree.set_props(node, if here { Props::flex(1.0) } else { gone });
        }
        tree.set_props(slot.foot, if actions > 1 { Props::default() } else { gone });
        tree.set_props(
            slot.action.node(),
            if action { Props::default() } else { gone },
        );
        tree.set_props(
            slot.progress.node(),
            if progress { Props::default() } else { gone },
        );
    }

    /// The icon, the title over the line, in `room`.
    fn measure(&self, i: usize, room: f32) -> Size {
        let message = self.slots[i].message.borrow();
        let Some((_, m)) = message.as_ref() else {
            return Size::ZERO;
        };
        let cx = &self.cx;
        let one = |text: &str, style| {
            cx.text
                .measure(text, style, cx.para().single_line(), f32::INFINITY)
                .map_or(0.0, |s| s.h)
        };
        let h = one(&m.title, Style::BODY_STRONG) + one(&m.line, Style::BODY);
        let least = if m.picture.is_some() {
            TOAST_PICTURE.1
        } else {
            BOX
        };
        Size::new(room.max(0.0), h.max(least).ceil())
    }

    fn paint(&self, i: usize, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
        let message = self.slots[i].message.borrow();
        let Some((_, m)) = message.as_ref() else {
            return Ok(());
        };
        let cx = &self.cx;
        let (w, h) = (size.Width, size.Height);
        let tint = if m.critical {
            status(DANGER, cx.theme)
        } else {
            m.tone.colour(cx).unwrap_or(cx.colour(TEXT_PRIMARY))
        };
        let wide = if let Some(p) = &m.picture {
            let (wide, tall) = TOAST_PICTURE;
            let at = (cx.snap(cx.x(0.0, wide, w)), 0.0, wide, tall);
            draw_pixels_round(dc, p, at, radius::XS)?;
            wide
        } else {
            let x = cx.snap(cx.x(0.0, BOX, w));
            draw(dc, m.icon, (x, 0.0), BOX, tint, cx.direction)?;
            BOX
        };
        let start = wide + space::SCALE[3];
        let room = (w - start).max(0.0);
        let title_h = cx
            .text
            .measure(
                &m.title,
                Style::BODY_STRONG,
                cx.para().single_line(),
                f32::INFINITY,
            )
            .map_or(0.0, |s| s.h);
        // Beside a picture, taller than they are, the two are in its middle.
        let line_h = cx
            .text
            .measure(&m.line, Style::BODY, cx.para().single_line(), f32::INFINITY)
            .map_or(0.0, |s| s.h)
            .max(if m.picture.is_some() {
                0.0
            } else {
                h - title_h
            });
        let top = ((h - title_h - line_h) / 2.0).max(0.0);
        line(
            cx,
            dc,
            &m.title,
            Style::BODY_STRONG,
            cx.colour(TEXT_PRIMARY),
            start,
            top + title_h / 2.0,
            room,
            w,
        )?;
        line(
            cx,
            dc,
            &m.line,
            Style::BODY,
            cx.colour(TEXT_SECONDARY),
            start,
            top + title_h + line_h / 2.0,
            room,
            w,
        )
    }

    fn push(&self, message: Message) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        // A free slot, or the oldest one's.
        let free = (0..self.slots.len())
            .find(|&i| self.slots[i].message.borrow().is_none() && !self.slots[i].leaving.get());
        let i = match free {
            Some(i) => i,
            None => {
                let oldest = self.order.borrow().first().copied().unwrap_or(0);
                self.clear(oldest);
                oldest
            }
        };
        let slot = &self.slots[i];
        let label = message.action.clone().unwrap_or_default();
        let others = message.others.clone();
        let share = message.progress;
        let critical = message.critical;
        *slot.message.borrow_mut() = Some((id, message));
        slot.leaving.set(false);
        slot.generation.set(slot.generation.get() + 1);
        self.order.borrow_mut().retain(|&k| k != i);
        self.order.borrow_mut().push(i);
        let report = |r: Result<()>| {
            if let Err(e) = r {
                self.cx.ui.report(&e);
            }
        };
        if others.is_empty() {
            report(slot.action.set_label(&label));
        }
        for (button, label) in slot.actions.iter().zip([label].iter().chain(&others)) {
            report(button.set_label(label));
        }
        if let Some(share) = share {
            report(slot.progress.set_value(Some(share)));
        }
        if let Some(s) = slot.shown.borrow().as_ref() {
            report(s.bar.SetIsVisible(critical));
            report(s.drawing.repaint());
        }
        let column = self.column;
        let node = slot.node;
        let weak = Weak::clone(&self.me);
        self.cx.change_tree(move |tree| {
            // The newest at the foot.
            tree.detach(node);
            tree.append(column, node);
            if let Some(me) = weak.upgrade() {
                me.fit(tree, i);
                me.put(tree);
            }
        });
        let weak = Weak::clone(&self.me);
        self.cx.when_laid_out(move || {
            if let Some(me) = weak.upgrade() {
                let slot = &me.slots[i];
                if slot
                    .message
                    .borrow()
                    .as_ref()
                    .is_some_and(|(k, _)| *k == id)
                {
                    tell(slot.root.SetIsVisible(true));
                    if let Err(e) = slot.moves.enter(Vector2 { X: 0.0, Y: 1.0 }, 0) {
                        me.cx.ui.report(&e);
                    }
                    me.cx.remap();
                    if !critical {
                        me.time(i);
                    }
                }
            }
        });
        id
    }

    /// Dismisses slot `i` after its time on the screen, unless the pointer
    /// is on it.
    fn time(&self, i: usize) {
        let slot = &self.slots[i];
        let generation = slot.generation.get();
        let asked = slot
            .message
            .borrow()
            .as_ref()
            .and_then(|(_, m)| m.lasts)
            .unwrap_or_default();
        let weak = Weak::clone(&self.me);
        let count = move || {
            let Some(me) = weak.upgrade() else {
                return;
            };
            let started = me.cx.ui.after(shows_for().max(asked), move || {
                if let Some(me) = weak.upgrade() {
                    let slot = &me.slots[i];
                    if slot.generation.get() == generation && !slot.hovered.get() {
                        tell(me.dismiss(i, None));
                    }
                }
            });
            tell(started);
        };
        if let Err(e) = self.cx.ui.when_shown(count) {
            self.cx.ui.report(&e);
        }
    }

    /// Slot `i` is free at once (its content taken by a new toast).
    fn clear(&self, i: usize) {
        let slot = &self.slots[i];
        let id = slot.message.borrow_mut().take().map(|(id, _)| id);
        slot.generation.set(slot.generation.get() + 1);
        slot.leaving.set(false);
        self.order.borrow_mut().retain(|&k| k != i);
        tell(slot.root.SetIsVisible(false));
        if let Some(id) = id {
            self.dismissed.call(id);
        }
    }

    /// Slot `i` leaves (towards `toward`; none: down), then is free.
    fn dismiss(&self, i: usize, toward: Option<Vector2>) -> Result<()> {
        let slot = &self.slots[i];
        let Some(id) = slot.message.borrow().as_ref().map(|(id, _)| *id) else {
            return Ok(());
        };
        if slot.leaving.replace(true) {
            return Ok(());
        }
        let generation = slot.generation.get() + 1;
        slot.generation.set(generation);
        self.order.borrow_mut().retain(|&k| k != i);
        self.cx.remap();
        let weak = Weak::clone(&self.me);
        let toward = toward.unwrap_or(Vector2 { X: 0.0, Y: 1.0 });
        slot.moves.leave(toward, 0, move || {
            let Some(me) = weak.upgrade() else {
                return;
            };
            let slot = &me.slots[i];
            if slot.generation.get() != generation {
                return;
            }
            slot.message.borrow_mut().take();
            slot.leaving.set(false);
            tell(slot.root.SetIsVisible(false));
            // Where a drag left it, for the next one.
            tell(slot.moves.offset(v3(0.0, 0.0), None));
            let weak = Weak::clone(&me.me);
            me.cx.change_tree(move |tree| {
                if let Some(me) = weak.upgrade() {
                    me.fit(tree, i);
                    me.put(tree);
                }
            });
            me.dismissed.call(id);
        })
    }

    fn act(&self, i: usize, k: usize) {
        let id = self.slots[i].message.borrow().as_ref().map(|(id, _)| *id);
        if let Some(id) = id {
            if let Err(e) = self.dismiss(i, None) {
                self.cx.ui.report(&e);
            }
            if k == 0 {
                self.acted.call(id);
            }
            self.chosen.call((id, k));
        }
    }

    /// Places slot `i`'s parts in its frame; one that showed and moved
    /// glides from where it was (`m.move`).
    fn place_slot(&self, tree: &Tree, i: usize) -> Result<()> {
        let slot = &self.slots[i];
        let r = tree.absolute(slot.node);
        let showing = slot.message.borrow().is_some() && r.w > 0.0;
        let was = slot.frame.replace(showing.then_some(r));
        if let (Some(old), true) = (was, showing) {
            let dy = old.y - r.y;
            if dy != 0.0 && !slot.leaving.get() {
                slot.moves.offset(v3(0.0, dy), None)?;
                slot.moves.offset(v3(0.0, 0.0), Some(MOVE))?;
            }
        }
        if let Some(s) = slot.shown.borrow().as_ref() {
            s.plate.set_size(&self.cx.ui, r.w, r.h)?;
            let t = tree.frame(slot.text);
            s.drawing.resize(&self.cx, (t.w, t.h))?;
            let inset = (TOAST_PAD - TOAST_BAR) / 2.0;
            let x = self.cx.x(inset, TOAST_BAR, r.w);
            s.bar
                .SetSize(v2(TOAST_BAR, (r.h - 2.0 * TOAST_PAD).max(0.0)))?;
            s.bar.SetOffset(v3(x, TOAST_PAD))?;
        }
        Ok(())
    }

    /// The slot dragged: it follows towards the end edge.
    fn drag(&self, i: usize, dx: f32) -> Result<()> {
        self.slots[i].dragged.set(dx);
        let along = if self.rtl() {
            (-dx).max(0.0)
        } else {
            dx.max(0.0)
        };
        let x = if self.rtl() { -along } else { along };
        self.slots[i].moves.offset(v3(x, 0.0), None)
    }

    fn let_go(&self, i: usize, dx: f32, cancelled: bool) -> Result<()> {
        let along = if self.rtl() { -dx } else { dx };
        let w = self.slots[i].frame.get().map_or(TOAST, |r| r.w);
        if !cancelled && along > w / 3.0 {
            let end = if self.rtl() { -1.0 } else { 1.0 };
            self.dismiss(i, Some(Vector2 { X: end, Y: 0.0 }))
        } else {
            self.slots[i].moves.offset(v3(0.0, 0.0), Some(MOVE))
        }
    }

    fn slot_at(&self, n: NodeId) -> Option<usize> {
        self.slots.iter().position(|s| s.node == n)
    }

    /// Whether a toast shows (or is leaving).
    fn any(&self) -> bool {
        self.slots.iter().any(|s| s.message.borrow().is_some())
    }

    /// Lays the stack out where it goes: at the foot of the work area, at
    /// its end, in its own window (`02` §9); at the window's when it has
    /// none. 16 DIP from the edges either way.
    fn put(&self, tree: &mut Tree) {
        let margin = space::SCALE[4];
        let own = self.float.borrow().is_some();
        tree.set_apart(self.column, own);
        tree.set_props(self.column, Props::default());
        let window = self.window.borrow().clone();
        if let Some(window) = window.filter(|_| own) {
            let room = popup::monitor_of(&window)
                .map_or(Size::new(f32::INFINITY, f32::INFINITY), |m| m.room);
            let size = tree.desired(self.column, room);
            if let Some(f) = popup::corner(&window, size, margin, self.rtl()) {
                tree.set_props(
                    self.column,
                    Props {
                        min: size,
                        max: size,
                        ..Props::default()
                    },
                );
                let view = tree.viewport();
                let start = if self.rtl() { view.w - f.x - f.w } else { f.x };
                tree.set_kind(
                    self.holder,
                    Kind::Padding(Insets {
                        start,
                        top: f.y,
                        end: 0.0,
                        bottom: 0.0,
                    }),
                );
                // It reaches the stack, so the stack keeps its size.
                tree.set_props(
                    self.holder,
                    Props {
                        min: Size::new((start + f.w).max(0.0), (f.y + f.h).max(0.0)),
                        ..Props::aligned(Align::Start, Align::Start)
                    },
                );
                return;
            }
        }
        tree.set_kind(self.holder, Kind::Padding(Insets::all(margin)));
        tree.set_props(self.holder, Props::aligned(Align::End, Align::End));
    }

    /// Lays the stack out again (its window moved: it stays where it is).
    fn relay(&self) {
        let weak = Weak::clone(&self.me);
        self.cx.change_tree(move |tree| {
            if let Some(me) = weak.upgrade() {
                me.put(tree);
            }
        });
    }

    /// Its own window, made the first time it hears from `window`.
    fn float(&self, window: &Window) {
        if self.window.borrow().is_some() {
            return;
        }
        *self.window.borrow_mut() = Some(window.clone());
        let made = PopupWindow::new(window, Band::Toast, Pass::Takes).and_then(|f| {
            f.set_part(self.column);
            if let Ok(parent) = self.apart.Parent() {
                parent.Children()?.Remove(&self.apart)?;
            }
            f.host().Children()?.InsertAtTop(&self.apart)?;
            Ok(f)
        });
        match made {
            Ok(f) => {
                let weak = Weak::clone(&self.me);
                f.stay(move || {
                    if let Some(me) = weak.upgrade() {
                        me.relay();
                    }
                });
                *self.float.borrow_mut() = Some(f);
                self.relay();
            }
            // It stays in the window.
            Err(e) => self.cx.ui.report(&e),
        }
    }
}

impl Widget for Toaster {
    fn node(&self) -> NodeId {
        self.0.holder
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let column = cx.ui.compositor().CreateContainerVisual()?;
        scene.show_apart(tree, me.column, &column, &me.apart)?;
        if me.float.borrow().is_none() {
            // In the window until it has its own: under the popups shown
            // before it.
            if let Ok(parent) = me.apart.Parent() {
                parent.Children()?.Remove(&me.apart)?;
            }
            me.layer.visual().Children()?.InsertAtBottom(&me.apart)?;
        }
        let danger = cx.plate(
            Look::new(TOAST_BAR / 2.0, status(DANGER, cx.theme), None),
            false,
        )?;
        for (i, slot) in me.slots.iter().enumerate() {
            scene.show_holding(tree, slot.node, &slot.root, &slot.body)?;
            let plate = GlassPlate::new(
                &cx.ui,
                Material::new(GlassKind::Frosted),
                Backdrop::Window,
                radius::MD,
                cx.theme,
                cx.scale,
            )?;
            slot.body.Children()?.InsertAtBottom(plate.visual())?;
            let bar = cx.sprite(&slot.body, &danger, (0.0, 0.0))?;
            bar.SetIsVisible(false)?;
            let text = cx.ui.compositor().CreateContainerVisual()?;
            scene.show(tree, slot.text, &text)?;
            let weak = Weak::clone(&me.me);
            let t = tree.frame(slot.text);
            let drawing = Drawing::new(
                cx,
                &text,
                (t.w, t.h),
                Box::new(move |dc, size| match weak.upgrade() {
                    Some(me) => me.paint(i, dc, size),
                    None => Ok(()),
                }),
            )?;
            *slot.shown.borrow_mut() = Some(SlotShown {
                plate,
                bar,
                drawing,
            });
            slot.action.show(tree, scene)?;
            for button in &slot.actions {
                button.show(tree, scene)?;
            }
            slot.progress.show(tree, scene)?;
            me.place_slot(tree, i)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        for (i, slot) in me.slots.iter().enumerate() {
            slot.action.place(tree)?;
            for button in &slot.actions {
                button.place(tree)?;
            }
            slot.progress.place(tree)?;
            me.place_slot(tree, i)?;
        }
        if let Some(f) = me.float.borrow().as_ref() {
            if me.any() {
                f.place(tree.absolute(me.column))?;
                if !f.shown() {
                    f.show();
                }
            } else {
                f.hide();
            }
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        for slot in &me.slots {
            if slot.message.borrow().is_none() {
                continue;
            }
            if slot.leaving.get() {
                continue;
            }
            map.insert(
                slot.node,
                Interactive {
                    focusable: false,
                    draggable: true,
                    cursor: Cursor::Arrow,
                    radius: radius::MD,
                    ..Interactive::default()
                },
            );
            for button in slot.buttons() {
                button.interactive(map);
            }
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        me.float(window);
        for slot in &me.slots {
            for button in slot.buttons() {
                if button.input(window, event)? {
                    return Ok(true);
                }
            }
        }
        match *event {
            Event::Hover(n, on) => {
                if let Some(i) = me.slot_at(n) {
                    let slot = &me.slots[i];
                    slot.hovered.set(on);
                    let critical = slot
                        .message
                        .borrow()
                        .as_ref()
                        .is_some_and(|(_, m)| m.critical);
                    // One that leaves lets go of the pointer: it is not to
                    // stay for that, unseen over what is under it.
                    if !on && !critical && !slot.leaving.get() {
                        // Its time starts again when the pointer leaves.
                        slot.generation.set(slot.generation.get() + 1);
                        me.time(i);
                    }
                    return Ok(true);
                }
            }
            Event::Drag(n, (dx, _)) => {
                if let Some(i) = me.slot_at(n) {
                    me.drag(i, dx)?;
                    return Ok(true);
                }
            }
            Event::DragEnd(n, cancelled) => {
                if let Some(i) = me.slot_at(n) {
                    let dx = me.slots[i].dragged.replace(0.0);
                    me.let_go(i, dx, cancelled)?;
                    return Ok(true);
                }
            }
            Event::DragStart(n) | Event::Press(n, _) | Event::Down(n, ..)
                if me.slot_at(n).is_some() =>
            {
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        for &i in me.order.borrow().iter() {
            let slot = &me.slots[i];
            let message = slot.message.borrow();
            let Some((_, m)) = message.as_ref() else {
                continue;
            };
            let role = if m.critical {
                Role::Alert
            } else {
                Role::Status
            };
            let mut a = Access::new(slot.node, role, m.title.clone());
            a.description = m.line.clone();
            out.push(a);
            for button in slot.buttons() {
                button.access(out);
            }
            if m.progress.is_some() {
                slot.progress.access(out);
            }
        }
    }
}
