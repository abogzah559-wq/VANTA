//! Pointer, wheel and keyboard input for the interactive nodes of a
//! window's layout tree.
//!
//! The app says which nodes take input ([`Interactive`]) and gives the
//! window a [`Map`] of them after each layout. [`Input`] turns what the
//! user does into [`Event`]s for those nodes:
//!
//! - **Pointer.** The node under the pointer is hovered. The primary
//!   button pressed on a node keeps the pointer to the window (capture):
//!   the node shows pressed while the pointer is over it and is invoked if
//!   the button comes up over it. A draggable node is dragged instead once
//!   the pointer has gone further than the system's drag distance; Esc or
//!   a lost capture cancels the drag.
//! - **Wheel.** A mouse wheel or a precision touchpad scrolls the innermost
//!   scroll node under the pointer that can still move that way, by
//!   pixels, else the one around it. A touchpad's inertia comes from
//!   Windows as more wheel input.
//! - **Focus.** Tab and Shift+Tab move the focus through the focusable
//!   nodes in the tree's order, round and round, scrolling the node into
//!   view; Enter, and Space when it comes up, invoke the focused node. The
//!   focus ring shows once the keyboard has moved the focus and hides when
//!   the pointer moves it, as in Windows.
//! - **Access keys.** Alt pressed and let go on its own shows the access
//!   key of each node that has one; typing one invokes its node, as does
//!   the key with Alt held. Esc, Alt again or a click hides them.
//! - **Shortcuts.** Key chords the window answers wherever the focus is,
//!   except chords without Ctrl or Alt while a node that takes text has
//!   it (function keys aside).
//! - **Text.** Typed characters and the IME's composition go to the
//!   focused node when it takes text.
//!
//! Nothing here calls Windows: the window tells it what happened and does
//! what it asks (capture, cursor, focus ring, IME; see `window`).

use std::collections::HashMap;

use crate::layout::{Direction, Kind, NodeId, Rect, ScrollAxis, ScrollState, Tree};
use crate::tokens::focus;

/// How far one line of the wheel scrolls, DIPs (Windows' wheel setting
/// says how many lines a notch is).
pub const WHEEL_LINE: f32 = 16.0;

/// The pointer's shape over a node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cursor {
    #[default]
    Arrow,
    /// Links.
    Hand,
    /// Text.
    Text,
    /// Dragged sideways: a column's edge, a splitter between columns.
    ResizeColumn,
    /// Dragged up and down.
    ResizeRow,
    /// Dragged by a corner along the diagonal that falls to the right.
    ResizeFalling,
    /// And along the one that rises to the right.
    ResizeRising,
    /// Dragged any way.
    Move,
    /// A part of what is under it is drawn from here.
    Cross,
    /// Nothing can be done here.
    NotAllowed,
}

/// A caption button of a window that draws its own title bar: Windows is
/// told the pointer is over that button (Windows 11 shows its snap layouts
/// over the maximize button).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Caption {
    Minimize,
    /// Maximize, or restore once maximized.
    Maximize,
    Close,
}

/// What a node does with input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Interactive {
    /// Reached with Tab.
    pub focusable: bool,
    /// Off: never hovered, pressed, focused or invoked.
    pub enabled: bool,
    pub cursor: Cursor,
    /// The key that invokes it from the keyboard (see the module).
    pub access_key: Option<char>,
    /// Dragged, not invoked, when pressed and moved past the drag distance.
    pub draggable: bool,
    /// Takes typed text and the IME.
    pub text: bool,
    /// Its corner radius, DIPs: the focus ring's corners follow it.
    pub radius: f32,
    /// Told where the pointer is while it is over it ([`Event::Pointer`]).
    pub follows_pointer: bool,
    /// Enter invokes it, as Space does. Off for check boxes, switches and
    /// radio buttons, which Space alone sets (WAI-ARIA): Enter then comes as
    /// an [`Event::Key`].
    pub enter: bool,
    /// The focus ring goes round it. Off when it draws its own round a part
    /// of it (a slider's thumb): [`Input::focus_shown`] says when.
    pub ring: bool,
    /// It is a caption button in the window's title bar.
    pub caption: Option<Caption>,
    /// The group whose one chosen item Tab reaches: the focus goes along
    /// when another item is chosen.
    pub group: Option<NodeId>,
}

impl Default for Interactive {
    fn default() -> Self {
        Self {
            focusable: true,
            enabled: true,
            cursor: Cursor::Arrow,
            access_key: None,
            draggable: false,
            text: false,
            radius: 0.0,
            follows_pointer: false,
            enter: true,
            ring: true,
            caption: None,
            group: None,
        }
    }
}

/// An interactive node where the last layout put it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub node: NodeId,
    /// Its frame in the window, DIPs.
    pub rect: Rect,
    /// The part of the window it shows in: the root's frame inside the
    /// scroll viewports around it ([`Rect::EVERYWHERE`] inside them under a
    /// node shown apart, [`Tree::set_apart`]).
    pub clip: Rect,
    pub what: Interactive,
    /// The scroll node it is in, an index into [`Map::scrollers`].
    pub scroller: Option<usize>,
    /// The node shown apart it is in, if any ([`Tree::set_apart`]).
    pub part: Option<NodeId>,
}

/// What a node is in, as the map is walked: the part of the window that
/// shows it, its scroll node and its node shown apart.
#[derive(Clone, Copy)]
struct Within {
    clip: Rect,
    scroller: Option<usize>,
    part: Option<NodeId>,
}

/// A scroll node where the last layout put it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroller {
    pub node: NodeId,
    /// Its viewport in the window, DIPs.
    pub rect: Rect,
    /// The part of its viewport that shows.
    pub clip: Rect,
    pub axis: ScrollAxis,
    pub state: ScrollState,
    /// The wheel over it moves it ([`Map::wheel_only`]).
    pub wheel: bool,
    /// The scroll node around it.
    pub outer: Option<usize>,
}

/// The interactive nodes and the scroll nodes of a tree, in its order
/// (depth first, a node before its children: later ones are on top).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Map {
    pub targets: Vec<Target>,
    pub scrollers: Vec<Scroller>,
    pub direction: Direction,
}

impl Map {
    /// Reads `tree` as last laid out; `interactive` says which of its nodes
    /// take input.
    pub fn new(tree: &Tree, interactive: &HashMap<NodeId, Interactive>) -> Self {
        let mut map = Self {
            direction: tree.direction(),
            ..Self::default()
        };
        if let Some(root) = tree.root() {
            let within = Within {
                clip: tree.frame(root),
                scroller: None,
                part: None,
            };
            map.walk(tree, interactive, root, (0.0, 0.0), within);
        }
        map
    }

    /// The wheel moves only the scroll nodes `takes` says yes to.
    pub fn wheel_only(&mut self, takes: impl Fn(NodeId) -> bool) {
        for s in &mut self.scrollers {
            s.wheel = takes(s.node);
        }
    }

    fn walk(
        &mut self,
        tree: &Tree,
        interactive: &HashMap<NodeId, Interactive>,
        id: NodeId,
        origin: (f32, f32),
        within: Within,
    ) {
        let Within {
            clip,
            scroller,
            part,
        } = within;
        let f = tree.frame(id);
        let rect = Rect::new(origin.0 + f.x, origin.1 + f.y, f.w, f.h);
        // In a window of its own: not cut to this one.
        let (clip, part) = if tree.apart(id) {
            (Rect::EVERYWHERE, Some(id))
        } else {
            (clip, part)
        };
        if let Some(&what) = interactive.get(&id) {
            self.targets.push(Target {
                node: id,
                rect,
                clip,
                what,
                scroller,
                part,
            });
        }
        let (clip, scroller) = match tree.kind(id) {
            Kind::Scroll(axis) => {
                let inner = intersect(clip, rect);
                self.scrollers.push(Scroller {
                    node: id,
                    rect,
                    clip: inner,
                    axis: *axis,
                    state: tree.scroll(id),
                    wheel: true,
                    outer: scroller,
                });
                (inner, Some(self.scrollers.len() - 1))
            }
            _ => (clip, scroller),
        };
        for &child in tree.children(id) {
            let within = Within {
                clip,
                scroller,
                part,
            };
            self.walk(tree, interactive, child, (rect.x, rect.y), within);
        }
    }

    fn target(&self, node: NodeId) -> Option<&Target> {
        self.targets.iter().find(|t| t.node == node)
    }
}

/// Windows' input settings, in DIPs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// How far the pointer may go from where it was pressed, each way,
    /// before a drag starts.
    pub drag: (f32, f32),
    /// How near the click before a click must be, each way, and how soon
    /// (ms), to make a double click.
    pub double_click: (f32, f32),
    pub double_click_ms: u32,
    /// Lines a notch of the wheel scrolls; none: a page.
    pub wheel_lines: Option<u32>,
    /// Characters a notch of a sideways wheel scrolls.
    pub wheel_chars: u32,
}

impl Default for Settings {
    /// Windows' defaults at 100 %.
    fn default() -> Self {
        Self {
            drag: (4.0, 4.0),
            double_click: (2.0, 2.0),
            double_click_ms: 500,
            wheel_lines: Some(3),
            wheel_chars: 3,
        }
    }
}

/// A virtual-key code.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key(pub u16);

impl Key {
    pub const BACKSPACE: Self = Self(0x08);
    pub const TAB: Self = Self(0x09);
    pub const ENTER: Self = Self(0x0D);
    pub const SHIFT: Self = Self(0x10);
    pub const CONTROL: Self = Self(0x11);
    pub const ALT: Self = Self(0x12);
    pub const ESCAPE: Self = Self(0x1B);
    pub const SPACE: Self = Self(0x20);
    pub const PAGE_UP: Self = Self(0x21);
    pub const PAGE_DOWN: Self = Self(0x22);
    pub const END: Self = Self(0x23);
    pub const HOME: Self = Self(0x24);
    pub const LEFT: Self = Self(0x25);
    pub const UP: Self = Self(0x26);
    pub const RIGHT: Self = Self(0x27);
    pub const DOWN: Self = Self(0x28);
    pub const INSERT: Self = Self(0x2D);
    pub const DELETE: Self = Self(0x2E);
    /// The context-menu key.
    pub const CONTEXT_MENU: Self = Self(0x5D);

    /// The key of a letter or a digit.
    pub const fn of(c: char) -> Self {
        Self(c.to_ascii_uppercase() as u16)
    }

    /// F1 to F24.
    pub const fn f(n: u8) -> Self {
        Self(0x6F + n as u16)
    }

    fn function(self) -> bool {
        (0x70..=0x87).contains(&self.0)
    }

    /// Shift, Ctrl or Alt, either side.
    fn modifier(self) -> bool {
        matches!(self.0, 0x10..=0x12 | 0xA0..=0xA5)
    }

    /// Keys that move or act rather than type.
    fn navigation(self) -> bool {
        self.function()
            || matches!(
                self,
                Self::BACKSPACE
                    | Self::TAB
                    | Self::ENTER
                    | Self::ESCAPE
                    | Self::SPACE
                    | Self::PAGE_UP
                    | Self::PAGE_DOWN
                    | Self::END
                    | Self::HOME
                    | Self::LEFT
                    | Self::UP
                    | Self::RIGHT
                    | Self::DOWN
                    | Self::DELETE
                    | Self::CONTEXT_MENU
            )
    }
}

/// The modifier keys held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        ..Self::NONE
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ..Self::NONE
    };
    pub const ALT: Self = Self {
        alt: true,
        ..Self::NONE
    };
}

/// A key with the modifiers held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub mods: Mods,
    pub key: Key,
}

impl Chord {
    pub const fn new(mods: Mods, key: Key) -> Self {
        Self { mods, key }
    }
}

/// How a node was invoked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Pointer,
    Keyboard,
    AccessKey,
    /// Assistive technology or another program, through UI Automation
    /// (an invoke, a toggle, a selection, an expansion; see
    /// [`crate::access`]).
    Automation,
}

/// A value given to a node from outside the keyboard and the pointer.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A slider's, a stepper's: within its range.
    Number(f64),
    /// A field's whole text.
    Text(String),
}

/// What [`Input`] tells the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The pointer came over the node (`true`) or left it.
    Hover(NodeId, bool),
    /// The pointer is at this point (DIPs, in the window) over the node,
    /// which follows the pointer: sent after its `Hover` and as the
    /// pointer moves over it.
    Pointer(NodeId, (f32, f32)),
    /// The node shows pressed (`true`) or no longer.
    Press(NodeId, bool),
    /// The primary button went down on the node at this point (DIPs): the
    /// count of clicks in a row (2: a double click).
    Down(NodeId, (f32, f32), u32),
    Invoke(NodeId, By),
    /// The node took (`true`) or lost the focus.
    Focus(NodeId, bool),
    DragStart(NodeId),
    /// How far the pointer is from where the drag started, DIPs.
    Drag(NodeId, (f32, f32)),
    /// The drag ended; `true`: cancelled.
    DragEnd(NodeId, bool),
    /// The scroll node goes to this offset (from the start edge and the
    /// top): `Tree::scroll_to` it, lay out and give the window a new map.
    /// [`Input::scrolled_finely`] says how it came.
    Scroll(NodeId, (f32, f32)),
    /// The wheel pushed a scroll node already at its end on by this much
    /// (DIPs, from the start edge and down): it may stretch and spring
    /// back. The innermost under the pointer that scrolls that way hears
    /// it, once none of them could move.
    Overscroll(NodeId, (f32, f32)),
    /// A key nothing here used, for the focused node (or the window when
    /// none has the focus): arrows, Home, End, Page Up and Down, Delete...
    Key(Option<NodeId>, Chord),
    /// Text typed into the focused node.
    Text(NodeId, String),
    /// A character typed while a node that takes no text has the focus (or
    /// none has): a list's type-ahead.
    Char(Option<NodeId>, char),
    /// The IME's composition in the focused node, and its caret (in
    /// characters); empty when it ends.
    Compose(NodeId, String, usize),
    /// A shortcut the window was given.
    Shortcut(u32),
    /// The context menu was asked for over a node, at the pointer, or
    /// from the keyboard (no point) for the focused node.
    ContextMenu(Option<NodeId>, Option<(f32, f32)>),
    /// The access keys show (`true`) or no longer.
    AccessKeys(bool),
    /// Assistive technology set the node's value (UI Automation's value
    /// and range value patterns): a slider takes a number, a field its
    /// whole text, as if the user had made it so.
    SetValue(NodeId, Value),
    /// The window was maximized or restored, or became active or inactive:
    /// what its title bar shows.
    Frame {
        maximized: bool,
        active: bool,
    },
}

/// Where the focus ring goes: round `rect`, whose corners have `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub rect: Rect,
    pub radius: f32,
    pub clip: Rect,
    /// Its element is held down: the element shrinks (`02` §5), and the
    /// ring with it.
    pub pressed: bool,
    /// The node shown apart its element is in: the ring shows in that
    /// node's window.
    pub part: Option<NodeId>,
}

/// An access key on show, for the node at `rect`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tip {
    pub key: char,
    pub rect: Rect,
    pub clip: Rect,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    node: NodeId,
    from: (f32, f32),
    /// The pointer is over its node.
    over: bool,
    dragging: bool,
}

#[derive(Clone, Copy, Debug)]
struct Click {
    node: NodeId,
    at: (f32, f32),
    time: u32,
    count: u32,
}

/// A window's input state (see the module).
#[derive(Debug, Default)]
pub struct Input {
    map: Map,
    settings: Settings,
    shortcuts: Vec<(Chord, u32)>,
    /// Where the pointer is in the window, when it is.
    pointer: Option<(f32, f32)>,
    hover: Option<NodeId>,
    press: Option<Press>,
    /// Space is held on this node.
    space: Option<NodeId>,
    focus: Option<NodeId>,
    /// What had the focus until it was greyed: Tab goes on from there.
    was: Option<NodeId>,
    /// The focus ring shows: the keyboard moved the focus last.
    visible: bool,
    /// The window has the keyboard focus.
    active: bool,
    /// Alt is down and no other key went down since.
    alt_alone: bool,
    tips: bool,
    last_click: Option<Click>,
    /// The last scroll came in fractions of a notch.
    fine: bool,
}

impl Input {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    pub fn map(&self) -> &Map {
        &self.map
    }

    /// Takes the map of a new layout. What is pressed or focused stays so
    /// while its node is still there and still takes it; the hover follows
    /// what is now under the pointer.
    pub fn set_map(&mut self, map: Map) -> Vec<Event> {
        let mut out = Vec::new();
        self.map = map;
        if let Some(p) = self.press {
            if self.usable(p.node).is_none() {
                self.cancel_press(&mut out);
            }
        }
        if let Some(n) = self.space {
            if self.usable(n).is_none() {
                self.release_space(&mut out);
            }
        }
        if let Some(n) = self.focus {
            if !self.focusable(n) {
                let next = self.heir(n);
                if next.is_some() {
                    self.move_focus(next, self.visible, &mut out);
                } else {
                    self.focus = None;
                    self.was = Some(n);
                    out.push(Event::Focus(n, false));
                }
            }
        }
        if self.tips && self.tips().is_empty() {
            self.hide_tips(&mut out);
        }
        let hover = self.hover_at(self.pointer);
        self.set_hover(hover, &mut out);
        out
    }

    /// The enabled node under (`x`, `y`): of the nodes showing there, the
    /// one on top, when it is enabled.
    pub fn hit(&self, x: f32, y: f32) -> Option<NodeId> {
        self.target_at(x, y).map(|t| t.node)
    }

    /// The enabled node under (`x`, `y`), as [`Input::hit`] finds it, and
    /// what it takes (a title bar asks whether it is a caption button).
    pub fn target_at(&self, x: f32, y: f32) -> Option<&Target> {
        self.map
            .targets
            .iter()
            .rev()
            .find(|t| contains(t.rect, x, y) && contains(t.clip, x, y))
            .filter(|t| t.what.enabled)
    }

    pub fn hovered(&self) -> Option<NodeId> {
        self.hover
    }

    /// The node that shows pressed.
    pub fn pressed(&self) -> Option<NodeId> {
        self.press
            .filter(|p| p.over || p.dragging)
            .map(|p| p.node)
            .or(self.space)
    }

    pub fn focused(&self) -> Option<NodeId> {
        self.focus
    }

    /// The focused node takes text.
    pub fn focused_text(&self) -> bool {
        self.focus
            .and_then(|n| self.usable(n))
            .is_some_and(|t| t.what.text)
    }

    /// The window should keep the pointer: a button is down on a node.
    pub fn capturing(&self) -> bool {
        self.press.is_some()
    }

    /// The pointer's shape: the pressed node's, else the hovered node's.
    pub fn cursor(&self) -> Cursor {
        self.press
            .map(|p| p.node)
            .or(self.hover)
            .and_then(|n| self.usable(n))
            .map_or(Cursor::Arrow, |t| t.what.cursor)
    }

    /// Whether the last [`Event::Scroll`] came in fractions of a wheel's
    /// notch (a precision touchpad, whose scrolling is smooth as it comes);
    /// not after a whole notch or the keyboard bringing a node into view.
    pub fn scrolled_finely(&self) -> bool {
        self.fine
    }

    /// Whether the focus shows: the window has the keyboard focus and the
    /// keyboard moved it last.
    pub fn focus_shown(&self) -> bool {
        self.active && self.visible && self.focus.is_some()
    }

    /// Where the focus ring shows, if it does.
    pub fn ring(&self) -> Option<Ring> {
        if !self.focus_shown() {
            return None;
        }
        let focus = self.focus?;
        let t = self.usable(focus).filter(|t| t.what.ring)?;
        Some(Ring {
            rect: t.rect,
            radius: t.what.radius,
            clip: t.clip,
            pressed: self.pressed() == Some(focus),
            part: t.part,
        })
    }

    /// The access keys on show.
    pub fn tips(&self) -> Vec<Tip> {
        if !self.tips {
            return Vec::new();
        }
        self.map
            .targets
            .iter()
            .filter(|t| t.what.enabled && shows(t))
            .filter_map(|t| {
                t.what.access_key.map(|key| Tip {
                    key: upper(key),
                    rect: t.rect,
                    clip: t.clip,
                })
            })
            .collect()
    }

    // The pointer.

    pub fn pointer_move(&mut self, x: f32, y: f32) -> Vec<Event> {
        self.pointer = Some((x, y));
        let mut out = Vec::new();
        if let Some(mut p) = self.press {
            let (dx, dy) = (x - p.from.0, y - p.from.1);
            let draggable = self.usable(p.node).is_some_and(|t| t.what.draggable);
            if p.dragging {
                out.push(Event::Drag(p.node, (dx, dy)));
            } else if draggable {
                let (w, h) = self.settings.drag;
                if dx.abs() > w || dy.abs() > h {
                    p.dragging = true;
                    out.push(Event::DragStart(p.node));
                    out.push(Event::Drag(p.node, (dx, dy)));
                }
            } else {
                let over = self.hit(x, y) == Some(p.node);
                if over != p.over {
                    p.over = over;
                    out.push(Event::Press(p.node, over));
                }
            }
            self.press = Some(p);
        }
        let hover = self.hover_at(self.pointer);
        self.set_hover(hover, &mut out);
        if let Some(node) = self.hover {
            if self.usable(node).is_some_and(|t| t.what.follows_pointer) {
                out.push(Event::Pointer(node, (x, y)));
            }
        }
        out
    }

    /// The pointer left the window.
    pub fn pointer_leave(&mut self) -> Vec<Event> {
        self.pointer = None;
        let mut out = Vec::new();
        let hover = self.hover_at(None);
        self.set_hover(hover, &mut out);
        out
    }

    /// The primary button went down at (`x`, `y`); `time` is when, in
    /// milliseconds (the message's time).
    pub fn pointer_down(&mut self, x: f32, y: f32, time: u32) -> Vec<Event> {
        self.pointer = Some((x, y));
        let mut out = Vec::new();
        self.hide_tips(&mut out);
        if self.press.is_some() {
            return out;
        }
        let Some(node) = self.hit(x, y) else {
            return out;
        };
        let s = self.settings;
        let count = match self.last_click {
            Some(c)
                if c.node == node
                    && time.wrapping_sub(c.time) <= s.double_click_ms
                    && (x - c.at.0).abs() <= s.double_click.0
                    && (y - c.at.1).abs() <= s.double_click.1 =>
            {
                c.count + 1
            }
            _ => 1,
        };
        self.last_click = Some(Click {
            node,
            at: (x, y),
            time,
            count,
        });
        self.press = Some(Press {
            node,
            from: (x, y),
            over: true,
            dragging: false,
        });
        self.set_hover(Some(node), &mut out);
        if self.focusable(node) {
            self.move_focus(Some(node), false, &mut out);
        }
        out.push(Event::Press(node, true));
        out.push(Event::Down(node, (x, y), count));
        out
    }

    /// The primary button came up at (`x`, `y`).
    pub fn pointer_up(&mut self, x: f32, y: f32) -> Vec<Event> {
        self.pointer = Some((x, y));
        let mut out = Vec::new();
        if let Some(p) = self.press.take() {
            if p.dragging {
                out.push(Event::DragEnd(p.node, false));
                out.push(Event::Press(p.node, false));
            } else if p.over {
                out.push(Event::Press(p.node, false));
                if self.hit(x, y) == Some(p.node) {
                    out.push(Event::Invoke(p.node, By::Pointer));
                }
            }
        }
        let hover = self.hover_at(self.pointer);
        self.set_hover(hover, &mut out);
        out
    }

    /// The window lost the pointer it kept.
    pub fn capture_lost(&mut self) -> Vec<Event> {
        let mut out = Vec::new();
        self.cancel_press(&mut out);
        out
    }

    /// The wheel turned at (`x`, `y`) by `notches` (sideways, then up and
    /// down; positive to the right and down; fractions from a precision
    /// touchpad). Shift turns an up-and-down wheel sideways. Returns
    /// whether a scroll node took it.
    pub fn wheel(
        &mut self,
        x: f32,
        y: f32,
        notches: (f32, f32),
        shift: bool,
    ) -> (Vec<Event>, bool) {
        let mut out = Vec::new();
        let (mut nx, mut ny) = notches;
        if shift && nx == 0.0 {
            (nx, ny) = (ny, 0.0);
        }
        let rtl = self.map.direction == Direction::Rtl;
        let mut at = self
            .map
            .scrollers
            .iter()
            .rposition(|s| s.wheel && contains(s.clip, x, y));
        let fine = nx.fract() != 0.0 || ny.fract() != 0.0;
        // The innermost that scrolls the way the wheel pushes, and how far.
        let mut pushed = None;
        while let Some(i) = at {
            let s = self.map.scrollers[i];
            let (sx, sy) = s.axis.scrolls();
            let lines = |viewport: f32| match self.settings.wheel_lines {
                Some(n) => n as f32 * WHEEL_LINE,
                None => viewport,
            };
            let chars = self.settings.wheel_chars as f32 * WHEEL_LINE;
            // From the start edge: right to left, the right is the start.
            let mut dx = if rtl { -nx } else { nx } * chars;
            let mut dy = ny * lines(s.state.viewport.h);
            if sx && !sy && dx == 0.0 {
                // Up and down moves what scrolls only sideways towards its
                // end.
                dx = ny * lines(s.state.viewport.w);
                dy = 0.0;
            }
            let offset = s.state.offset;
            let to = clamped(&s, (offset.0 + dx, offset.1 + dy));
            if to != offset {
                self.map.scrollers[i].state.offset = to;
                self.fine = fine;
                out.push(Event::Scroll(s.node, to));
                return (out, true);
            }
            let push = (if sx { dx } else { 0.0 }, if sy { dy } else { 0.0 });
            if pushed.is_none() && push != (0.0, 0.0) {
                pushed = Some((s.node, push));
            }
            at = s.outer;
        }
        match pushed {
            Some((node, push)) => {
                out.push(Event::Overscroll(node, push));
                (out, true)
            }
            None => (out, false),
        }
    }

    /// The context menu was asked for: at (`x`, `y`) with the pointer, or
    /// (none) from the keyboard.
    pub fn context_menu(&mut self, at: Option<(f32, f32)>) -> Vec<Event> {
        let node = match at {
            Some((x, y)) => self.hit(x, y),
            None => self.focus,
        };
        vec![Event::ContextMenu(node, at)]
    }

    // The keyboard.

    /// The window took (`true`) or lost the keyboard focus.
    pub fn activate(&mut self, active: bool) -> Vec<Event> {
        let mut out = Vec::new();
        self.active = active;
        if !active {
            self.alt_alone = false;
            self.hide_tips(&mut out);
            self.release_space(&mut out);
        }
        out
    }

    /// Moves the focus to `node` (none: to no node); `visible` shows the
    /// focus ring and brings the node into view (none: as it was).
    pub fn focus(&mut self, node: Option<NodeId>, visible: Option<bool>) -> Vec<Event> {
        let mut out = Vec::new();
        let node = node.filter(|&n| self.focusable(n));
        self.move_focus(node, visible.unwrap_or(self.visible), &mut out);
        if let (Some(n), Some(true)) = (node, visible) {
            self.bring_into_view(n, &mut out);
        }
        out
    }

    /// Answers `chord` with [`Event::Shortcut`] `id` (see the module).
    pub fn add_shortcut(&mut self, chord: Chord, id: u32) {
        self.shortcuts.retain(|&(c, _)| c != chord);
        self.shortcuts.push((chord, id));
    }

    pub fn remove_shortcut(&mut self, id: u32) {
        self.shortcuts.retain(|&(_, i)| i != id);
    }

    /// A key went down; `repeat`: it is held. Returns whether it was used.
    pub fn key_down(&mut self, chord: Chord, repeat: bool) -> (Vec<Event>, bool) {
        let mut out = Vec::new();
        let Chord { mods, key } = chord;
        if key == Key::ALT {
            if !repeat {
                self.alt_alone = true;
            }
            return (out, false);
        }
        // Alt with any other key, Shift too (Windows' own to change the
        // keyboard's language).
        self.alt_alone = false;
        if key.modifier() {
            return (out, false);
        }
        let shortcut = self.shortcuts.iter().find(|&&(c, _)| c == chord);
        if let Some(&(_, id)) = shortcut {
            let plain = !mods.ctrl && !mods.alt && !key.function();
            if !(plain && self.focused_text()) {
                self.hide_tips(&mut out);
                out.push(Event::Shortcut(id));
                return (out, true);
            }
        }
        if self.tips {
            if key == Key::ESCAPE {
                self.hide_tips(&mut out);
                return (out, true);
            }
            if !key.navigation() {
                // Its character picks an access key.
                return (out, true);
            }
            self.hide_tips(&mut out);
        }
        let plain = mods == Mods::NONE;
        match key {
            Key::TAB if !mods.ctrl && !mods.alt && self.tab(mods.shift, &mut out) => {
                return (out, true);
            }
            Key::ESCAPE if self.press.is_some_and(|p| p.dragging) => {
                self.cancel_press(&mut out);
                return (out, true);
            }
            Key::ENTER if plain => {
                let enter = |n: &NodeId| self.usable(*n).is_some_and(|t| t.what.enter);
                if let Some(n) = self.invokable().filter(enter) {
                    if !repeat {
                        out.push(Event::Invoke(n, By::Keyboard));
                    }
                    return (out, true);
                }
            }
            Key::SPACE if plain => {
                if let Some(n) = self.invokable() {
                    if !repeat && self.space.is_none() {
                        self.space = Some(n);
                        out.push(Event::Press(n, true));
                    }
                    return (out, true);
                }
            }
            _ => {}
        }
        out.push(Event::Key(self.focus, chord));
        (out, false)
    }

    /// A key came up. Returns whether it was used.
    pub fn key_up(&mut self, key: Key) -> (Vec<Event>, bool) {
        let mut out = Vec::new();
        if key == Key::ALT {
            if !std::mem::take(&mut self.alt_alone) {
                return (out, false);
            }
            if self.tips {
                self.hide_tips(&mut out);
            } else {
                self.tips = true;
                if self.tips().is_empty() {
                    self.tips = false;
                } else {
                    out.push(Event::AccessKeys(true));
                }
            }
            return (out, true);
        }
        if key == Key::SPACE {
            if let Some(n) = self.space.take() {
                out.push(Event::Press(n, false));
                if self.focus == Some(n) {
                    out.push(Event::Invoke(n, By::Keyboard));
                }
                return (out, true);
            }
        }
        (out, false)
    }

    /// A character typed. Returns whether it was used.
    pub fn char(&mut self, c: char) -> (Vec<Event>, bool) {
        let mut out = Vec::new();
        if self.tips {
            if let Some(n) = self.access(c) {
                self.hide_tips(&mut out);
                self.invoke_access(n, &mut out);
            }
            return (out, true);
        }
        match self.focus {
            Some(n) if self.focused_text() && !c.is_control() => {
                out.push(Event::Text(n, c.to_string()));
                (out, true)
            }
            _ if !c.is_control() => {
                out.push(Event::Char(self.focus, c));
                (out, false)
            }
            _ => (out, false),
        }
    }

    /// A character typed with Alt held. Returns whether it was used.
    pub fn alt_char(&mut self, c: char) -> (Vec<Event>, bool) {
        let mut out = Vec::new();
        match self.access(c) {
            Some(n) => {
                self.hide_tips(&mut out);
                self.invoke_access(n, &mut out);
                (out, true)
            }
            None => (out, false),
        }
    }

    /// The IME's composition: `text`, its caret at `caret` (characters);
    /// empty when it ends.
    pub fn compose(&mut self, text: String, caret: usize) -> Vec<Event> {
        match self.focus {
            Some(n) if self.focused_text() => vec![Event::Compose(n, text, caret)],
            _ => Vec::new(),
        }
    }

    /// Text the IME gives when a composition is done.
    pub fn commit(&mut self, text: String) -> Vec<Event> {
        match self.focus {
            Some(n) if self.focused_text() && !text.is_empty() => vec![Event::Text(n, text)],
            _ => Vec::new(),
        }
    }

    // Helpers.

    fn usable(&self, node: NodeId) -> Option<&Target> {
        self.map.target(node).filter(|t| t.what.enabled)
    }

    fn focusable(&self, node: NodeId) -> bool {
        self.usable(node).is_some_and(|t| t.what.focusable)
    }

    /// The focused node, when Enter and Space invoke it.
    fn invokable(&self) -> Option<NodeId> {
        self.focus
            .filter(|&n| self.usable(n).is_some_and(|t| !t.what.text))
    }

    /// What is hovered with the pointer at `at`: while a node is pressed,
    /// that node when the pointer is over it (or drags it), else nothing.
    fn hover_at(&self, at: Option<(f32, f32)>) -> Option<NodeId> {
        let hit = at.and_then(|(x, y)| self.hit(x, y));
        match self.press {
            Some(p) if p.dragging => Some(p.node),
            Some(p) => (hit == Some(p.node)).then_some(p.node),
            None => hit,
        }
    }

    fn set_hover(&mut self, node: Option<NodeId>, out: &mut Vec<Event>) {
        if node != self.hover {
            if let Some(old) = self.hover {
                out.push(Event::Hover(old, false));
            }
            if let Some(new) = node {
                out.push(Event::Hover(new, true));
            }
            self.hover = node;
        }
    }

    fn cancel_press(&mut self, out: &mut Vec<Event>) {
        if let Some(p) = self.press.take() {
            if p.dragging {
                out.push(Event::DragEnd(p.node, true));
            }
            if p.over || p.dragging {
                out.push(Event::Press(p.node, false));
            }
            let hover = self.hover_at(self.pointer);
            self.set_hover(hover, out);
        }
    }

    fn release_space(&mut self, out: &mut Vec<Event>) {
        if let Some(n) = self.space.take() {
            out.push(Event::Press(n, false));
        }
    }

    fn hide_tips(&mut self, out: &mut Vec<Event>) {
        if std::mem::take(&mut self.tips) {
            out.push(Event::AccessKeys(false));
        }
    }

    fn move_focus(&mut self, node: Option<NodeId>, visible: bool, out: &mut Vec<Event>) {
        self.visible = visible;
        self.was = None;
        if node == self.focus {
            return;
        }
        self.release_space(out);
        if let Some(old) = self.focus {
            out.push(Event::Focus(old, false));
        }
        if let Some(new) = node {
            out.push(Event::Focus(new, true));
        }
        self.focus = node;
    }

    /// Who has the focus after `node`, an item of a group that is not the
    /// chosen one any more: the one that is.
    fn heir(&self, node: NodeId) -> Option<NodeId> {
        let group = self.usable(node)?.what.group?;
        let chosen =
            |t: &&Target| t.what.group == Some(group) && t.what.enabled && t.what.focusable;
        self.map.targets.iter().find(chosen).map(|t| t.node)
    }

    /// Tab: the next focusable node in the tree's order (with Shift, the
    /// one before), round and round. Whether there was one.
    fn tab(&mut self, back: bool, out: &mut Vec<Event>) -> bool {
        let order: Vec<NodeId> = self
            .map
            .targets
            .iter()
            .filter(|t| t.what.enabled && t.what.focusable)
            .map(|t| t.node)
            .collect();
        if order.is_empty() {
            return false;
        }
        let n = order.len();
        let at = self.focus.and_then(|f| order.iter().position(|&o| o == f));
        // What had the focus was greyed: on from where it is.
        let before = self.was.and_then(|w| {
            let at = self.map.targets.iter().position(|t| t.node == w)?;
            let focusable = |t: &&Target| t.what.enabled && t.what.focusable;
            Some(self.map.targets[..at].iter().filter(focusable).count())
        });
        let next = match (at, back) {
            (None, false) => before.unwrap_or(0) % n,
            (None, true) => (before.unwrap_or(0) + n - 1) % n,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.move_focus(Some(order[next]), true, out);
        self.bring_into_view(order[next], out);
        true
    }

    /// Scrolls the scroll nodes around `node`, innermost first, by as
    /// little as shows it whole with room for its focus ring (its start
    /// when it is larger).
    fn bring_into_view(&mut self, node: NodeId, out: &mut Vec<Event>) {
        let Some(t) = self.map.target(node).copied() else {
            return;
        };
        let rtl = self.map.direction == Direction::Rtl;
        // The ring's reach in pixels, as DIPs: as much or more at any scale.
        let reach = focus::GAP_PX + focus::RING_PX;
        let mut rect = Rect::new(
            t.rect.x - reach,
            t.rect.y - reach,
            t.rect.w + 2.0 * reach,
            t.rect.h + 2.0 * reach,
        );
        let mut at = t.scroller;
        while let Some(i) = at {
            let s = self.map.scrollers[i];
            let (sx, sy) = s.axis.scrolls();
            let dx = if sx {
                if rtl {
                    // From the right edge.
                    -reveal(-(rect.x + rect.w), rect.w, -(s.rect.x + s.rect.w), s.rect.w)
                } else {
                    reveal(rect.x, rect.w, s.rect.x, s.rect.w)
                }
            } else {
                0.0
            };
            let dy = if sy {
                reveal(rect.y, rect.h, s.rect.y, s.rect.h)
            } else {
                0.0
            };
            let offset = s.state.offset;
            let logical = if rtl { -dx } else { dx };
            let to = clamped(&s, (offset.0 + logical, offset.1 + dy));
            if to != offset {
                self.map.scrollers[i].state.offset = to;
                self.fine = false;
                out.push(Event::Scroll(s.node, to));
                let moved = to.0 - offset.0;
                rect.x -= if rtl { -moved } else { moved };
                rect.y -= to.1 - offset.1;
            }
            at = s.outer;
        }
    }

    /// The enabled node on show whose access key is `c` (case aside).
    fn access(&self, c: char) -> Option<NodeId> {
        let want = fold(c);
        self.map
            .targets
            .iter()
            .find(|t| t.what.enabled && shows(t) && t.what.access_key.map(fold) == Some(want))
            .map(|t| t.node)
    }

    fn invoke_access(&mut self, node: NodeId, out: &mut Vec<Event>) {
        if self.focusable(node) {
            self.move_focus(Some(node), true, out);
        }
        out.push(Event::Invoke(node, By::AccessKey));
    }
}

/// Access keys for `labels`, in order, the way Windows asks them to be
/// chosen: the label's first letter, else the first letter of another of
/// its words (words of more than three letters first: "and", "of" say
/// little), else another letter of it, each only when not yet taken (case
/// aside); none when every letter is. An Arabic word's article (ال, وال)
/// is passed over until then: its letters begin most words and say
/// nothing of any.
pub fn access_keys(labels: &[&str]) -> Vec<Option<char>> {
    let mut taken: Vec<char> = Vec::new();
    let initial = |w: &&str| w.chars().find(|c| c.is_alphabetic());
    let long = |w: &&&str| w.chars().filter(|c| c.is_alphabetic()).count() > 3;
    labels
        .iter()
        .map(|label| {
            let words: Vec<&str> = label.split_whitespace().map(stem).collect();
            let (first, rest) = words
                .split_first()
                .map_or((None, &[][..]), |(f, r)| (Some(f), r));
            let initials = first
                .and_then(initial)
                .into_iter()
                .chain(rest.iter().filter(long).filter_map(initial))
                .chain(rest.iter().filter(|w| !long(w)).filter_map(initial));
            let letters = words.iter().flat_map(|w| w.chars());
            let all = label.chars();
            let key = initials
                .chain(letters)
                .chain(all)
                .filter(|c| c.is_alphabetic())
                .find(|&c| !taken.contains(&fold(c)));
            if let Some(k) = key {
                taken.push(fold(k));
            }
            key
        })
        .collect()
}

/// `word` without the Arabic article it starts with, if a word is left.
fn stem(word: &str) -> &str {
    ["وال", "ال"]
        .iter()
        .find_map(|article| word.strip_prefix(article))
        .filter(|rest| rest.chars().filter(|c| c.is_alphabetic()).count() >= 2)
        .unwrap_or(word)
}

fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

fn contains(r: Rect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

pub(crate) fn intersect(a: Rect, b: Rect) -> Rect {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y1 = (a.y + a.h).min(b.y + b.h);
    Rect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
}

/// Some of the target shows.
fn shows(t: &Target) -> bool {
    let r = intersect(t.rect, t.clip);
    r.w > 0.0 && r.h > 0.0
}

/// `offset` within what the scroll node can show, on the axes it scrolls.
fn clamped(s: &Scroller, offset: (f32, f32)) -> (f32, f32) {
    let (sx, sy) = s.axis.scrolls();
    let (extent, viewport) = (s.state.extent, s.state.viewport);
    (
        if sx {
            offset.0.clamp(0.0, (extent.w - viewport.w).max(0.0))
        } else {
            s.state.offset.0
        },
        if sy {
            offset.1.clamp(0.0, (extent.h - viewport.h).max(0.0))
        } else {
            s.state.offset.1
        },
    )
}

/// How far a view must move (positive: towards the end) to show the span
/// at `start`, `size` long, inside the view at `view`, `length` long:
/// nothing when it shows whole, else as little as shows it, its start when
/// it is longer than the view.
fn reveal(start: f32, size: f32, view: f32, length: f32) -> f32 {
    if start < view || size > length {
        start - view
    } else if start + size > view + length {
        start + size - (view + length)
    } else {
        0.0
    }
}
