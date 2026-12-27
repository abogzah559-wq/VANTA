//! Text fields (`02` §7): one line of text, typed, edited and selected with
//! the keyboard, the pointer and the IME.
//!
//! - [`TextField`]: [`FIELD`] high, `r.sm`, an input's plate (edged with
//!   `line.strong`) that the pointer lifts as any control's; focused, a
//!   2-DIP line along its foot (Windows 11's): the accent, or the colour
//!   of a warning or an error under it. Its text is `body`, the placeholder
//!   `text.secondary`. While it has the focus and some text, a clear button
//!   melts in at its end (opacity and scale, `m.snap`) and empties it. A
//!   line under it ([`Note`]) says what is wrong or what to know: its icon
//!   in the status colour, which edges the field too, its words
//!   `text.secondary`. Disabled, its icon and words are muted.
//! - A search field ([`TextField::search`]): the search icon at its start;
//!   Escape empties it (and is given back when it is empty).
//! - A text area ([`TextField::area`]): lines of text that wrap, as many
//!   high as it is made for (WinUI's TextBox with `AcceptsReturn`): Enter
//!   starts a line, Up and Down go a line, Home and End to the line's ends
//!   (with Ctrl, the text's); what does not fit scrolls in it to keep the
//!   caret in view. It has no clear button.
//!
//! Editing is [`crate::edit`]'s, as Windows' edit controls: typing replaces
//! the selection; Backspace and Delete (with Ctrl, a word); the arrows by a
//! cluster (with Ctrl a word, with Shift selecting; right to left they go
//! the way they point); Home, End; Ctrl+A; Ctrl+C, Ctrl+X, Ctrl+V (and
//! Ctrl+Insert, Shift+Delete, Shift+Insert) through the clipboard; Ctrl+Z,
//! Ctrl+Y and Ctrl+Shift+Z. A press puts the caret there, a drag selects,
//! a double press a word, a triple the whole. Tab into it selects the whole
//! (Windows' dialogs). Selected text shows on the accent, in the text on
//! the accent, while it has the focus.
//!
//! The caret blinks at Windows' rate and stops after Windows' caret
//! time-out, standing; it is as wide as Windows' caret. The IME's
//! composition shows underlined at the caret, and its windows open there.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::{ID2D1DeviceContext, D2D1_ANTIALIAS_MODE_ALIASED};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCaretBlinkTime, SystemParametersInfoW, SPI_GETCARETTIMEOUT, SPI_GETCARETWIDTH,
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows::UI::Composition::{AnimationIterationBehavior, ContainerVisual, SpriteVisual};

use super::{
    input, muted, rect, v2, v3, Access, Base, Context, Drawing, Handler, Look, Pin, Plate, Role,
    Widget, CLEAR,
};
use crate::access::{byte_at, utf16_at, TextView};
use crate::edit::{Edit, Move};
use crate::icon::{draw, Icon};
use crate::input::{intersect, Chord, Cursor, Event, Interactive, Key, Mods, Value};
use crate::layout::{Align, Direction, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, SNAP};
use crate::scene::Scene;
use crate::surface::{d2d, ui_color};
use crate::text::{Style, TextLayout};
use crate::tokens::widget::{
    COMBO_BUTTON_END, FIELD, FIELD_CLEAR, FIELD_ICON_INSET, FIELD_PAD, FIELD_WIDTH, ICON_GAP,
    NOTE_GAP,
};
use crate::tokens::{
    icon::BOX, radius, status, text_on, Color, DANGER, INFO, TEXT_PRIMARY, TEXT_SECONDARY, WARN,
};
use crate::ui::tell;
use crate::window::Window;

/// What a field's note says: how much it matters, and the sentence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub level: Level,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// What to know: `info`'s icon, `text.secondary`.
    Info,
    /// What may go wrong: `warn`, its sentence `text.primary`.
    Warn,
    /// What is wrong: `danger`, its sentence `text.primary`.
    Danger,
}

impl Level {
    pub(super) fn colour(self, cx: &Context) -> Color {
        status(
            match self {
                Level::Info => INFO,
                Level::Warn => WARN,
                Level::Danger => DANGER,
            },
            cx.theme,
        )
    }

    fn icon(self) -> Icon {
        match self {
            Level::Info => Icon::Info,
            Level::Warn => Icon::TriangleExclamationPoint,
            Level::Danger => Icon::CircleExclamationPoint,
        }
    }
}

/// A text field (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct TextField(Rc<Inner>);

struct Inner {
    me: Weak<Inner>,
    /// The box: the node that takes the text.
    base: Base,
    /// The field: the box over its note.
    column: NodeId,
    clear: NodeId,
    note: NoteLine,
    search: bool,
    /// A combo box's field: the end keeps room for its button, and there
    /// is no clear button.
    combo: bool,
    /// The lines it shows: 1 for a field, more for a text area.
    lines: u32,
    /// Its text reads from the left in any language ([`TextField::as_code`]).
    code: Cell<bool>,
    label: String,
    /// The clear button's name, for assistive technology.
    clear_label: RefCell<String>,
    placeholder: RefCell<String>,
    edit: RefCell<Edit>,
    stops: RefCell<Vec<usize>>,
    /// The IME's composition and its caret (in characters).
    compose: RefCell<Option<(String, usize)>>,
    focused: Cell<bool>,
    /// Its window is the active one, as far as it was told.
    active: Cell<bool>,
    /// How far the text is moved to keep the caret in the box.
    scroll: Cell<f32>,
    /// While the pointer selects: where it went down (DIPs, in the window).
    down_at: Cell<Option<(f32, f32)>>,
    clear_shown: Cell<bool>,
    /// Tells a blink's end that still holds from one that was overtaken.
    generation: Cell<u64>,
    shown: RefCell<Option<Shown>>,
    on_change: Handler<String>,
    on_submit: Handler<String>,
    on_leave: Handler<String>,
}

struct Shown {
    plate: Plate,
    /// The line along the foot, in a holder clipped to the box's corners:
    /// its visual, and its fade.
    line: SpriteVisual,
    underline: Animated,
    holder: ContainerVisual,
    clip: windows::UI::Composition::CompositionRoundedRectangleGeometry,
    icon: Option<SpriteVisual>,
    area: ContainerVisual,
    drawing: Drawing,
    caret: SpriteVisual,
    clear: ContainerVisual,
    clear_moves: Animated,
    clear_plate: Plate,
}

/// A note under a control: a leaf as tall as its sentence, which wraps
/// under the control and never widens it; its icon in the status colour.
/// What a text field and a hotkey field say under them.
pub(super) struct NoteLine {
    pub(super) node: NodeId,
    note: Rc<RefCell<Option<Note>>>,
    shown: RefCell<Option<NoteShown>>,
}

struct NoteShown {
    root: ContainerVisual,
    drawing: Drawing,
}

impl NoteLine {
    pub(super) fn new(cx: &Rc<Context>, tree: &mut Tree) -> Self {
        let note: Rc<RefCell<Option<Note>>> = Rc::default();
        let text = Rc::clone(&cx.text);
        let measured = Rc::clone(&note);
        let para = cx.para();
        let node = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |space: Size| {
                let Some(n) = measured.borrow().clone() else {
                    return Size::ZERO;
                };
                let room = (space.w - BOX - ICON_GAP).max(1.0);
                let s = text
                    .measure(&n.text, Style::CAPTION, para, room)
                    .unwrap_or(Size::ZERO);
                Size::new(BOX + ICON_GAP + s.w, s.h.max(BOX) + NOTE_GAP)
            }))),
            Props::default(),
        );
        Self {
            node,
            note,
            shown: RefCell::default(),
        }
    }

    pub(super) fn get(&self) -> Option<Note> {
        self.note.borrow().clone()
    }

    /// Says `note`: whether that changed it (then lay the tree out).
    pub(super) fn set(&self, tree: &mut Tree, note: Option<Note>) -> Result<bool> {
        if *self.note.borrow() == note {
            return Ok(false);
        }
        *self.note.borrow_mut() = note;
        let props = tree.props(self.node);
        tree.set_props(self.node, props);
        if let Some(s) = self.shown.borrow().as_ref() {
            s.drawing.repaint()?;
        }
        Ok(true)
    }

    /// Makes its visual (after the control's).
    pub(super) fn show(&self, cx: &Rc<Context>, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let root = cx.ui.compositor().CreateContainerVisual()?;
        scene.show(tree, self.node, &root)?;
        let r = tree.frame(self.node);
        let (weak_cx, note) = (Rc::downgrade(cx), Rc::downgrade(&self.note));
        let drawing = Drawing::new(
            cx,
            &root,
            (r.w, r.h),
            Box::new(move |dc, size| {
                let (Some(cx), Some(note)) = (weak_cx.upgrade(), note.upgrade()) else {
                    return Ok(());
                };
                let Some(n) = note.borrow().clone() else {
                    return Ok(());
                };
                paint_note(&cx, &n, dc, size)
            }),
        )?;
        *self.shown.borrow_mut() = Some(NoteShown { root, drawing });
        self.place(cx, tree)
    }

    pub(super) fn place(&self, cx: &Context, tree: &Tree) -> Result<()> {
        if let Some(n) = self.shown.borrow().as_ref() {
            let r = tree.frame(self.node);
            n.drawing.resize(cx, (r.w.max(1.0), r.h.max(1.0)))?;
            n.root.SetIsVisible(r.h > 0.0)?;
        }
        Ok(())
    }
}

/// A note's icon and its sentence, from the start edge.
fn paint_note(
    cx: &Context,
    n: &Note,
    dc: &ID2D1DeviceContext,
    size: windows::Foundation::Size,
) -> Result<()> {
    let w = size.Width;
    let gap = ICON_GAP;
    let x = cx.x(0.0, BOX, w);
    draw(
        dc,
        n.level.icon(),
        (x, NOTE_GAP),
        BOX,
        n.level.colour(cx),
        cx.direction,
    )?;
    let room = (w - BOX - gap).max(1.0);
    let layout = cx.text.layout(&n.text, Style::CAPTION, cx.para(), room)?;
    let colour = cx.colour(TEXT_SECONDARY);
    let tx = cx.x(BOX + gap, room, w);
    let ty = NOTE_GAP + ((BOX - layout.line_height()) / 2.0).max(0.0);
    layout.draw(dc, cx.snap(tx), cx.snap(ty), colour)
}

impl TextField {
    /// A field named `label` (for assistive technology; the app shows the
    /// label beside it) showing `placeholder` while empty. It is
    /// [`FIELD_WIDTH`] wide unless the app gives its node another width.
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, label: &str, placeholder: &str) -> Result<Self> {
        Self::make(cx, tree, label, placeholder, false, false, 1)
    }

    /// A text area `lines` high (at least 2; see the module).
    pub fn area(
        cx: &Rc<Context>,
        tree: &mut Tree,
        label: &str,
        placeholder: &str,
        lines: u32,
    ) -> Result<Self> {
        Self::make(cx, tree, label, placeholder, false, false, lines.max(2))
    }

    /// A combo box's field (see `combo`).
    pub(super) fn combo(
        cx: &Rc<Context>,
        tree: &mut Tree,
        label: &str,
        placeholder: &str,
    ) -> Result<Self> {
        Self::make(cx, tree, label, placeholder, false, true, 1)
    }

    /// A search field (see the module).
    pub fn search(
        cx: &Rc<Context>,
        tree: &mut Tree,
        label: &str,
        placeholder: &str,
    ) -> Result<Self> {
        Self::make(cx, tree, label, placeholder, true, false, 1)
    }

    fn make(
        cx: &Rc<Context>,
        tree: &mut Tree,
        label: &str,
        placeholder: &str,
        search: bool,
        combo: bool,
        lines: u32,
    ) -> Result<Self> {
        let high = box_height(cx, lines);
        let clear_leaf = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(FIELD_CLEAR, FIELD_CLEAR))),
            Props::default(),
        );
        let pad = (FIELD - FIELD_CLEAR) / 2.0;
        let clear = tree.add(
            Kind::Padding(Insets {
                start: 0.0,
                top: 0.0,
                end: pad,
                bottom: 0.0,
            }),
            Props::aligned(Align::End, Align::Center),
        );
        tree.append(clear, clear_leaf);
        let field = tree.add(
            Kind::Overlay,
            Props {
                min: Size::new(0.0, high),
                max: Size::new(f32::INFINITY, high),
                ..Props::default()
            },
        );
        tree.append(field, clear);
        let note = NoteLine::new(cx, tree);
        // As wide as a field is unless the app sizes it: its note wraps
        // under it and never widens it.
        let column = tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props {
                min: Size::new(FIELD_WIDTH, 0.0),
                max: Size::new(FIELD_WIDTH, f32::INFINITY),
                ..Props::default()
            },
        );
        tree.append(column, field);
        tree.append(column, note.node);
        let base = Base::control(cx, field, radius::SM)?;
        base.without_shrink();
        let edit = if lines > 1 {
            Edit::default().with_lines()
        } else {
            Edit::default()
        };
        Ok(Self(Rc::new_cyclic(|me| Inner {
            me: me.clone(),
            base,
            column,
            clear: clear_leaf,
            note,
            search,
            combo,
            lines,
            code: Cell::new(false),
            label: label.to_owned(),
            clear_label: RefCell::default(),
            placeholder: RefCell::new(placeholder.to_owned()),
            stops: RefCell::new(crate::edit::char_stops(edit.text())),
            edit: RefCell::new(edit),
            compose: RefCell::default(),
            focused: Cell::new(false),
            active: Cell::new(true),
            scroll: Cell::new(0.0),
            down_at: Cell::new(None),
            clear_shown: Cell::new(false),
            generation: Cell::new(0),
            shown: RefCell::default(),
            on_change: Handler::default(),
            on_submit: Handler::default(),
            on_leave: Handler::default(),
        })))
    }

    /// Its text is a code, read from the left in any language (a colour's
    /// `#7C6CFF`, whose `#` Arabic's direction puts at its other end). It
    /// starts where the field's text does.
    pub fn as_code(self) -> Self {
        self.0.code.set(true);
        self
    }

    /// Names the clear button for assistive technology.
    pub fn name_clear(&self, name: &str) {
        *self.0.clear_label.borrow_mut() = name.to_owned();
    }

    /// The box's frame in the window.
    pub fn box_frame(&self) -> Rect {
        self.0.base.frame()
    }

    /// The box: the node that takes the text.
    pub fn field_node(&self) -> NodeId {
        self.0.base.node
    }

    /// Its note's node, under the box; a control that holds the field may
    /// put it under more than the box (the colour picker's whole row).
    pub(super) fn note_node(&self) -> NodeId {
        self.0.note.node
    }

    /// The clear button's node.
    pub fn clear_node(&self) -> NodeId {
        self.0.clear
    }

    pub fn text(&self) -> String {
        self.0.edit.borrow().text().to_owned()
    }

    /// The selection (byte offsets) and the caret.
    pub fn selection(&self) -> (std::ops::Range<usize>, usize) {
        let e = self.0.edit.borrow();
        (e.selection(), e.caret())
    }

    /// Puts `text` in it (not as the user's edit: nothing to undo, no
    /// change told). The caret goes to its end while it has the focus, else
    /// to its start, which shows (as Windows' edit controls).
    pub fn set_text(&self, text: &str) -> Result<()> {
        let me = &self.0;
        {
            let mut e = me.edit.borrow_mut();
            e.set_text(text);
            if !me.focused.get() {
                e.put(0, false);
            }
        }
        me.scroll.set(0.0);
        me.changed(false)
    }

    /// It takes at most `max` characters.
    pub fn set_max(&self, max: usize) {
        let mut e = self.0.edit.borrow_mut();
        let now = std::mem::take(&mut *e);
        *e = now.with_max(max);
    }

    pub fn set_placeholder(&self, text: &str) -> Result<()> {
        *self.0.placeholder.borrow_mut() = text.to_owned();
        self.0.repaint()
    }

    /// The line under it; lay the tree out after.
    pub fn set_note(&self, tree: &mut Tree, note: Option<Note>) -> Result<()> {
        if self.0.note.set(tree, note)? {
            self.0.restyle()?;
        }
        Ok(())
    }

    pub fn note(&self) -> Option<Note> {
        self.0.note.get()
    }

    /// `f` is called with the text after each of the user's changes.
    pub fn on_change(&self, f: impl Fn(String) + 'static) {
        self.0.on_change.set(f);
    }

    /// `f` is called with the text when Enter is pressed in it.
    pub fn on_submit(&self, f: impl Fn(String) + 'static) {
        self.0.on_submit.set(f);
    }

    /// `f` is called with the text when the keyboard leaves it: for another
    /// control, or with its window for another program's.
    pub fn on_leave(&self, f: impl Fn(String) + 'static) {
        self.0.on_leave.set(f);
    }

    pub fn enabled(&self) -> bool {
        self.0.base.enabled()
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
            self.0.repaint()?;
        }
        Ok(())
    }

    /// Whether the clear button shows (or is coming).
    pub fn clear_shown(&self) -> bool {
        self.0.clear_shown.get()
    }

    /// Where the caret is (DIPs, in the window), while it shows.
    pub fn caret(&self) -> Option<Rect> {
        let me = &self.0;
        if !me.caret_on() {
            return None;
        }
        let (x, y, h) = me.caret_at()?;
        let f = me.base.frame();
        Some(Rect::new(f.x + x, f.y + y, me.caret_width(), h))
    }
}

/// A box `lines` high: a field's, or a text area's lines with a field's
/// room above and below its one.
fn box_height(cx: &Context, lines: u32) -> f32 {
    if lines <= 1 {
        return FIELD;
    }
    let line = super::line_height(cx, Style::BODY);
    lines as f32 * line + (FIELD - line)
}

/// Windows' caret blink time (none: it does not blink), its time-out and
/// its width in pixels.
fn caret_settings() -> (Option<u32>, u32, u32) {
    // SAFETY: plain reads of settings.
    let blink = unsafe { GetCaretBlinkTime() };
    let mut timeout = 5000u32;
    let mut width = 1u32;
    // SAFETY: each writes a u32 to the value given.
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETCARETTIMEOUT,
            0,
            Some((&raw mut timeout).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
        let _ = SystemParametersInfoW(
            SPI_GETCARETWIDTH,
            0,
            Some((&raw mut width).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    let blink = (blink != 0 && blink != u32::MAX).then_some(blink);
    (blink, timeout, width.max(1))
}

impl Inner {
    fn cx(&self) -> &Rc<Context> {
        &self.base.cx
    }

    fn rtl(&self) -> bool {
        self.cx().rtl()
    }

    /// Where the text area starts and how wide its ends are: (start pad,
    /// end pad).
    fn pads(&self) -> (f32, f32) {
        let start = if self.search {
            FIELD_ICON_INSET + BOX + ICON_GAP
        } else {
            FIELD_PAD
        };
        let end = if self.combo {
            FIELD_CLEAR + COMBO_BUTTON_END + 4.0
        } else if self.clear_shown.get() {
            FIELD_CLEAR + (FIELD - FIELD_CLEAR) / 2.0 + 4.0
        } else {
            FIELD_PAD
        };
        (start, end)
    }

    /// The text area's left edge in the box and its width.
    fn area(&self) -> (f32, f32) {
        let (w, _) = self.base.size();
        let (start, end) = self.pads();
        let left = if self.rtl() { end } else { start };
        (left, (w - start - end).max(1.0))
    }

    /// What is laid out: the text with the composition at the caret; the
    /// composition's range.
    fn shown_text(&self) -> (String, Option<std::ops::Range<usize>>) {
        let e = self.edit.borrow();
        match self.compose.borrow().as_ref() {
            Some((c, _)) if !c.is_empty() => {
                let at = e.caret();
                let mut t = e.text().to_owned();
                t.insert_str(at, c);
                (t, Some(at..at + c.len()))
            }
            _ => (e.text().to_owned(), None),
        }
    }

    fn layout(&self, text: &str) -> Result<Rc<TextLayout>> {
        let cx = self.cx();
        let mut para = cx.para();
        if self.code.get() {
            para.direction = Direction::Ltr;
        }
        if self.multi() {
            let (_, w) = self.area();
            return cx.text.layout(text, Style::BODY, para, w);
        }
        cx.text
            .layout(text, Style::BODY, para.single_line(), f32::INFINITY)
    }

    /// A text area (more than one line).
    fn multi(&self) -> bool {
        self.lines > 1
    }

    /// A text area's room above its first line (and under its last).
    fn top(&self) -> f32 {
        ((FIELD - super::line_height(self.cx(), Style::BODY)) / 2.0).round()
    }

    /// Where a laid-out text's top is in the box: centred in a field; in a
    /// text area under its room, moved up by its scroll.
    fn text_y(&self, layout: &TextLayout, h: f32) -> f32 {
        if self.multi() {
            self.top() - self.scroll.get()
        } else {
            ((h - layout.size().h) / 2.0).round()
        }
    }

    /// The text index at `(x, y)` in a laid-out text: past a character's
    /// trailing half, the next stop.
    fn hit_index(&self, layout: &TextLayout, text: &str, x: f32, y: f32) -> usize {
        let hit = layout.hit(x, y);
        if hit.trailing {
            let stops = self.stops.borrow();
            stops
                .iter()
                .copied()
                .find(|&s| s > hit.index)
                .unwrap_or(text.len())
        } else {
            hit.index
        }
    }

    /// Up or Down in a text area: the caret a line up or down, as near
    /// across as it was; none past the first or the last.
    fn line_step(&self, down: bool, extend: bool) -> Result<()> {
        let text = self.edit.borrow().text().to_owned();
        let layout = self.layout(&text)?;
        let c = layout.caret(self.edit.borrow().caret(), false);
        let y = if down {
            c.y + c.h * 1.5
        } else {
            c.y - c.h * 0.5
        };
        if y < 0.0 || y > layout.size().h {
            return Ok(());
        }
        let i = self.hit_index(&layout, &text, c.x, y);
        self.edit.borrow_mut().put(i, extend);
        self.changed(false)
    }

    /// Home or End in a text area: the caret to its line's start or end.
    fn line_end(&self, end: bool, extend: bool) -> Result<()> {
        let text = self.edit.borrow().text().to_owned();
        let layout = self.layout(&text)?;
        let c = layout.caret(self.edit.borrow().caret(), false);
        let far = layout.size().w + 1000.0;
        let x = if end != self.rtl() { far } else { -1000.0 };
        let mut i = self.hit_index(&layout, &text, x, c.y + c.h / 2.0);
        // A line broken for want of room ends where the next one starts: the
        // caret stays on its own, before the space it was broken at.
        if end && layout.caret(i, false).y > c.y {
            let stops = self.stops.borrow();
            i = stops.iter().rev().copied().find(|&s| s < i).unwrap_or(i);
        }
        self.edit.borrow_mut().put(i, extend);
        self.changed(false)
    }

    /// The caret's index in the shown text.
    fn caret_index(&self) -> usize {
        let e = self.edit.borrow();
        match self.compose.borrow().as_ref() {
            Some((c, chars)) if !c.is_empty() => {
                let within = c.char_indices().nth(*chars).map_or(c.len(), |(i, _)| i);
                e.caret() + within
            }
            _ => e.caret(),
        }
    }

    /// The left of the laid-out text in the area (a text area's lines are
    /// as wide as it, each placed by its paragraph).
    fn origin(&self, layout: &TextLayout, area_w: f32) -> f32 {
        if self.multi() {
            0.0
        } else if self.rtl() {
            area_w - layout.size().w + self.scroll.get()
        } else {
            -self.scroll.get()
        }
    }

    /// The caret's place in the box: x, top and height.
    fn caret_at(&self) -> Option<(f32, f32, f32)> {
        let (text, _) = self.shown_text();
        let layout = self.layout(&text).ok()?;
        let (left, w) = self.area();
        let c = layout.caret(self.caret_index(), false);
        let (_, h) = self.base.size();
        let x = left + self.origin(&layout, w) + c.x;
        if self.multi() {
            return Some((x, self.top() + c.y - self.scroll.get(), c.h));
        }
        Some((x, ((h - c.h) / 2.0).round(), c.h))
    }

    fn caret_width(&self) -> f32 {
        let (_, _, px) = caret_settings();
        px as f32 / self.cx().scale
    }

    /// The caret shows: focused in a window that is active (or pinned so),
    /// and enabled.
    fn caret_on(&self) -> bool {
        let focused = self.focused.get() && self.active.get();
        self.base.enabled() && (focused || self.base.pinned() == Some(Pin::Focus))
    }

    /// Moves the text so the caret shows in the area.
    fn keep_caret(&self) -> Result<()> {
        let (text, _) = self.shown_text();
        let layout = self.layout(&text)?;
        let (_, w) = self.area();
        if self.multi() {
            // Down its lines: the caret's line kept between its room above
            // and below.
            let shows = (self.base.size().1 - 2.0 * self.top()).max(1.0);
            let room = (layout.size().h - shows).max(0.0);
            let c = layout.caret(self.caret_index(), false);
            let mut scroll = self.scroll.get().clamp(0.0, room);
            if c.y < scroll {
                scroll = c.y;
            } else if c.y + c.h > scroll + shows {
                scroll = c.y + c.h - shows;
            }
            self.scroll.set(scroll.clamp(0.0, room));
            return Ok(());
        }
        let cx = layout.caret(self.caret_index(), false).x;
        // Its size leaves the spaces at its end out: the caret after them
        // needs room too.
        let over = if self.rtl() {
            -cx
        } else {
            cx - layout.size().w
        };
        let room = (layout.size().w + over.max(0.0) + 1.0 - w).max(0.0);
        let mut scroll = self.scroll.get().clamp(0.0, room);
        let at = if self.rtl() {
            w - layout.size().w + scroll + cx
        } else {
            cx - scroll
        };
        let last = w - 1.0;
        if at > last {
            scroll += if self.rtl() { -(at - last) } else { at - last };
        } else if at < 0.0 {
            scroll += if self.rtl() { -at } else { at };
        }
        self.scroll.set(scroll.clamp(0.0, room));
        Ok(())
    }

    /// The text index under a point in the window (a field's one line
    /// whatever `y`).
    fn index_at(&self, x: f32, y: f32) -> usize {
        let e = self.edit.borrow();
        let text = e.text().to_owned();
        drop(e);
        let Ok(layout) = self.layout(&text) else {
            return 0;
        };
        let (left, w) = self.area();
        let f = self.base.frame();
        let lx = x - f.x - left - self.origin(&layout, w);
        let ly = if self.multi() {
            y - f.y - self.text_y(&layout, f.h)
        } else {
            layout.size().h / 2.0
        };
        self.hit_index(&layout, &text, lx, ly)
    }

    /// After the text, the caret or the composition changed: the stops,
    /// the scroll, the drawing, the caret, the clear button; `told`: the
    /// user changed the text.
    fn changed(&self, told: bool) -> Result<()> {
        {
            let text = self.edit.borrow().text().to_owned();
            let stops = self.layout(&text).map(|l| l.stops());
            *self.stops.borrow_mut() = stops.unwrap_or_else(|_| crate::edit::char_stops(&text));
        }
        self.show_clear()?;
        self.keep_caret()?;
        self.repaint()?;
        self.place_caret()?;
        self.blink()?;
        if told {
            let text = self.edit.borrow().text().to_owned();
            self.on_change.call(text);
        }
        Ok(())
    }

    fn repaint(&self) -> Result<()> {
        if let Some(s) = self.shown.borrow().as_ref() {
            s.drawing.repaint()?;
        }
        Ok(())
    }

    /// Its look: an input's plate, edged by the note's colour.
    fn look(&self) -> Look {
        let cx = self.cx();
        let mut look = input(cx, radius::SM, self.base.enabled());
        if let Some(n) = self.note.get() {
            if n.level != Level::Info && self.base.enabled() {
                look.line = Some(n.level.colour(cx));
            }
        }
        look
    }

    /// The line along its foot: the colour of a warning or an error under
    /// it, else the accent.
    fn foot(&self) -> Color {
        let cx = self.cx();
        match self.note.get() {
            Some(n) if n.level != Level::Info && self.base.enabled() => n.level.colour(cx),
            _ => cx.accent,
        }
    }

    /// Its icon's colour: muted while it is disabled.
    fn quiet(&self) -> Color {
        if self.base.enabled() {
            self.cx().colour(TEXT_SECONDARY)
        } else {
            muted(self.cx())
        }
    }

    fn restyle(&self) -> Result<()> {
        if let Some(s) = self.shown.borrow().as_ref() {
            let cx = self.cx();
            let c = cx.ui.compositor();
            s.line
                .SetBrush(&c.CreateColorBrushWithColor(ui_color(self.foot()))?)?;
            if let Some(icon) = &s.icon {
                icon.SetBrush(&cx.icon(Icon::Search, self.quiet(), BOX)?)?;
            }
            s.plate.set_look(self.cx(), self.look())?;
            s.plate.hover(self.base.hovered(), true)?;
            let on = self.caret_on();
            s.underline
                .opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))?;
        }
        Ok(())
    }

    /// The clear button shows while it has the focus and some text.
    fn show_clear(&self) -> Result<()> {
        let on = self.base.enabled()
            && !self.combo
            && !self.multi()
            && self.focused.get()
            && !self.edit.borrow().text().is_empty();
        if self.clear_shown.replace(on) == on {
            return Ok(());
        }
        if let Some(s) = self.shown.borrow().as_ref() {
            let k = if on { 1.0 } else { 0.5 };
            s.clear_moves
                .opacity(if on { 1.0 } else { 0.0 }, Some(SNAP))?;
            s.clear_moves.scale(v3s(k), Some(SNAP))?;
        }
        self.cx().remap();
        Ok(())
    }

    fn place_caret(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let on = self.caret_on();
        s.caret.SetIsVisible(on)?;
        if on {
            if let Some((x, y, h)) = self.caret_at() {
                let cx = self.cx();
                s.caret.SetOffset(v3(cx.snap(x), y))?;
                s.caret.SetSize(v2(self.caret_width(), h))?;
            }
        }
        Ok(())
    }

    /// Restarts the caret's blink: on, then blinking until Windows' caret
    /// time-out, standing after.
    fn blink(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let _ = s
            .caret
            .StopAnimation(&windows::core::HSTRING::from("Opacity"));
        s.caret.SetOpacity(1.0)?;
        if !self.focused.get() || self.base.pinned().is_some() {
            return Ok(());
        }
        let (blink, timeout, _) = caret_settings();
        let Some(blink) = blink else {
            return Ok(());
        };
        let period = 2.0 * blink as f32 / 1000.0;
        // On for the first half, off for the second: a step, not a fade.
        let a = self.cx().motion().keyframes(
            period,
            &[
                (0.0, 1.0),
                (0.499, 1.0),
                (0.5, 0.0),
                (0.999, 0.0),
                (1.0, 1.0),
            ],
        )?;
        a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
        crate::motion::start_endless(&s.caret.cast()?, "Opacity", &a.cast()?)?;
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let caret = s.caret.clone();
        let me = self.me.clone();
        self.cx()
            .ui
            .after(Duration::from_millis(u64::from(timeout)), move || {
                let Some(me) = me.upgrade() else {
                    return;
                };
                if me.generation.get() == generation {
                    let _ = caret.StopAnimation(&windows::core::HSTRING::from("Opacity"));
                    tell(caret.SetOpacity(1.0));
                }
            })
    }

    fn arrange(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let cx = self.cx();
        let (w, h) = self.base.size();
        s.holder.SetSize(v2(w, h))?;
        s.clip.SetSize(v2(w, h))?;
        let line = cx.snap(2.0);
        s.underline.offset(v3(0.0, h - line), None)?;
        s.underline.size(v2(w, line), None)?;
        let (left, area_w) = self.area();
        s.area.SetOffset(v3(left, 0.0))?;
        s.drawing.resize(cx, (area_w, h))?;
        if let Some(icon) = &s.icon {
            let x = cx.x(FIELD_ICON_INSET, BOX, w);
            icon.SetOffset(v3(cx.snap(x), cx.snap((h - BOX) / 2.0)))?;
        }
        Ok(())
    }

    fn paint(
        me: &Weak<Inner>,
        dc: &ID2D1DeviceContext,
        size: windows::Foundation::Size,
    ) -> Result<()> {
        let Some(me) = me.upgrade() else {
            return Ok(());
        };
        let cx = me.cx();
        let (w, h) = (size.Width, size.Height);
        let (text, composed) = me.shown_text();
        let enabled = me.base.enabled();
        if text.is_empty() {
            let placeholder = me.placeholder.borrow();
            if placeholder.is_empty() {
                return Ok(());
            }
            let layout = me.layout(&placeholder)?;
            let colour = if enabled {
                cx.colour(TEXT_SECONDARY)
            } else {
                muted(cx)
            };
            if me.multi() {
                return layout.draw(dc, 0.0, me.top(), colour);
            }
            let x = if me.rtl() { w - layout.size().w } else { 0.0 };
            return layout.draw(dc, x, ((h - layout.size().h) / 2.0).round(), colour);
        }
        let layout = me.layout(&text)?;
        let x = me.origin(&layout, w);
        let y = me.text_y(&layout, h);
        let colour = if enabled {
            cx.colour(TEXT_PRIMARY)
        } else {
            muted(cx)
        };
        // The selection, while it has the focus (shifted past a
        // composition before it).
        let sel = {
            let e = me.edit.borrow();
            let mut r = e.selection();
            if let Some(c) = &composed {
                if r.start >= c.start {
                    r.start += c.len();
                    r.end += c.len();
                }
            }
            r
        };
        let rects = if me.focused.get() && !sel.is_empty() {
            layout.selection(sel)
        } else {
            Vec::new()
        };
        let accent = cx.accent;
        // SAFETY: drawing calls between BeginDraw and EndDraw.
        unsafe {
            let fill = dc.CreateSolidColorBrush(&d2d(accent), None)?;
            for r in &rects {
                dc.FillRectangle(&rect(x + r.x, y + r.y, r.w, r.h), &fill);
            }
        }
        layout.draw(dc, x, y, colour)?;
        let on = text_on(accent);
        for r in &rects {
            // SAFETY: as above; each clip is popped after its drawing.
            unsafe {
                dc.PushAxisAlignedClip(
                    &rect(x + r.x, y + r.y, r.w, r.h),
                    D2D1_ANTIALIAS_MODE_ALIASED,
                );
            }
            let drawn = layout.draw(dc, x, y, on);
            // SAFETY: pops the clip pushed above.
            unsafe { dc.PopAxisAlignedClip() };
            drawn?;
        }
        // The composition, underlined.
        if let Some(c) = composed {
            let px = super::pixel(dc);
            // SAFETY: as above.
            unsafe {
                let brush = dc.CreateSolidColorBrush(&d2d(colour), None)?;
                for r in layout.selection(c) {
                    dc.FillRectangle(&rect(x + r.x, y + r.y + r.h - 2.0 * px, r.w, px), &brush);
                }
            }
        }
        Ok(())
    }

    /// The user cleared it.
    fn clear_all(&self) -> Result<()> {
        let changed = {
            let mut e = self.edit.borrow_mut();
            e.select_all();
            let stops = self.stops.borrow();
            e.backspace(false, &stops)
        };
        if changed {
            self.changed(true)?;
        }
        Ok(())
    }

    fn key(&self, window: &Window, chord: Chord) -> Result<bool> {
        let Chord { mods, key } = chord;
        // A code runs left to right in every language.
        let rtl = self.rtl() && !self.code.get();
        let ctrl = mods.ctrl && !mods.alt;
        let shift = mods.shift;
        let stops = self.stops.borrow().clone();
        let mut e = self.edit.borrow_mut();
        let letter = |c: u8| key == Key(u16::from(c)) && ctrl && !shift;
        let multi = self.multi();
        let (edited, moved) = match key {
            Key::ENTER if mods == Mods::NONE && multi => (e.insert("\n"), false),
            Key::UP | Key::DOWN if multi && !mods.alt && !ctrl => {
                drop(e);
                return self.line_step(key == Key::DOWN, shift).map(|()| true);
            }
            Key::HOME | Key::END if multi && !mods.alt && !ctrl => {
                drop(e);
                return self.line_end(key == Key::END, shift).map(|()| true);
            }
            Key::LEFT | Key::RIGHT if !mods.alt => {
                let back = (key == Key::LEFT) != rtl;
                let how = if back {
                    Move::Back { word: ctrl }
                } else {
                    Move::On { word: ctrl }
                };
                e.go(how, shift, &stops);
                (false, true)
            }
            Key::HOME if !mods.alt => {
                e.go(Move::Start, shift, &stops);
                (false, true)
            }
            Key::END if !mods.alt => {
                e.go(Move::End, shift, &stops);
                (false, true)
            }
            Key::BACKSPACE if !mods.alt => (e.backspace(ctrl, &stops), false),
            Key::DELETE if shift && !ctrl => {
                drop(e);
                return self.cut(window).map(|()| true);
            }
            Key::DELETE if !mods.alt => (e.delete(ctrl, &stops), false),
            Key::INSERT if ctrl && !shift => {
                drop(e);
                self.copy(window);
                return Ok(true);
            }
            Key::INSERT if shift && !ctrl => {
                drop(e);
                return self.paste(window).map(|_| true);
            }
            _ if letter(b'A') => {
                e.select_all();
                (false, true)
            }
            _ if letter(b'C') => {
                drop(e);
                self.copy(window);
                return Ok(true);
            }
            _ if letter(b'X') => {
                drop(e);
                return self.cut(window).map(|()| true);
            }
            _ if letter(b'V') => {
                drop(e);
                return self.paste(window).map(|_| true);
            }
            _ if letter(b'Z') => (e.undo(), false),
            _ if letter(b'Y') => (e.redo(), false),
            _ if key == Key(u16::from(b'Z')) && ctrl && shift => (e.redo(), false),
            Key::ENTER if mods == Mods::NONE => {
                let text = e.text().to_owned();
                drop(e);
                self.on_submit.call(text);
                return Ok(true);
            }
            Key::ESCAPE if mods == Mods::NONE && self.search => {
                let empty = e.text().is_empty();
                drop(e);
                if empty {
                    return Ok(false);
                }
                self.clear_all()?;
                return Ok(true);
            }
            _ => return Ok(false),
        };
        drop(e);
        self.after(edited, moved)?;
        Ok(true)
    }

    /// The selection on the clipboard; whether there is one, and it is there.
    /// Nothing is borrowed meanwhile: Windows tells the clipboard's last
    /// owner, and this window may be asked something.
    fn copy(&self, window: &Window) -> bool {
        let taken = self.edit.borrow().selected().to_owned();
        !taken.is_empty() && clipboard::set(window, &taken)
    }

    /// The selection moved to the clipboard; it stays when it cannot be put
    /// there.
    fn cut(&self, window: &Window) -> Result<()> {
        if !self.copy(window) {
            return Ok(());
        }
        let cut = self.edit.borrow_mut().cut().is_some();
        self.after(cut, false)
    }

    /// What an input method is still composing becomes text as it stands: the
    /// field is left, or another place in it is chosen.
    fn settle(&self, window: &Window) -> Result<()> {
        let Some((text, _)) = self.compose.borrow_mut().take() else {
            return Ok(());
        };
        let typed = self.edit.borrow_mut().insert(&text);
        let window = window.clone();
        self.cx().when_laid_out(move || window.drop_composition());
        self.after(typed, true)
    }

    /// After a key: the text changed (`edited`) or the caret moved.
    fn after(&self, edited: bool, moved: bool) -> Result<()> {
        if edited {
            self.changed(true)
        } else if moved {
            self.changed(false)
        } else {
            Ok(())
        }
    }

    fn paste(&self, window: &Window) -> Result<()> {
        let Some(text) = clipboard::get(window) else {
            return Ok(());
        };
        let edited = self.edit.borrow_mut().insert(&text);
        self.after(edited, false)
    }

    /// The pointer at `(x, y)` (in the window) moves the caret there; the
    /// selection grows from where it was when `extend`.
    fn point(&self, x: f32, y: f32, extend: bool) -> Result<()> {
        let i = self.index_at(x, y);
        self.edit.borrow_mut().put(i, extend);
        self.changed(false)
    }
}

/// What a field shows, read by assistive technology (UI Automation's text
/// pattern): offsets in UTF-16 units, the field's own in bytes.
struct View(Weak<Inner>);

impl Inner {
    /// The keyboard left it: the app is told its text.
    fn left(&self) {
        let text = self.edit.borrow().text().to_owned();
        self.on_leave.call(text);
    }
}

impl TextView for View {
    fn text(&self) -> String {
        self.0
            .upgrade()
            .map(|me| me.edit.borrow().text().to_owned())
            .unwrap_or_default()
    }

    fn selection(&self) -> (usize, usize) {
        let Some(me) = self.0.upgrade() else {
            return (0, 0);
        };
        let e = me.edit.borrow();
        (
            utf16_at(e.text(), e.anchor()),
            utf16_at(e.text(), e.caret()),
        )
    }

    fn rects(&self, from: usize, to: usize) -> Vec<Rect> {
        let Some(me) = self.0.upgrade() else {
            return Vec::new();
        };
        let text = me.edit.borrow().text().to_owned();
        let Ok(layout) = me.layout(&text) else {
            return Vec::new();
        };
        let (a, b) = (byte_at(&text, from), byte_at(&text, to));
        let boxes = if a == b {
            vec![layout.caret(a, false)]
        } else {
            layout.selection(a..b)
        };
        // Where the text is drawn: its area in the box, centred down it.
        let (left, w) = me.area();
        let f = me.base.frame();
        let x = f.x + left + me.origin(&layout, w);
        let y = f.y + me.text_y(&layout, f.h);
        let area = Rect::new(f.x + left, f.y, w, f.h);
        boxes
            .into_iter()
            .map(|r| intersect(Rect::new(x + r.x, y + r.y, r.w, r.h), area))
            .collect()
    }

    fn offset_at(&self, x: f32, y: f32) -> usize {
        let Some(me) = self.0.upgrade() else {
            return 0;
        };
        let i = me.index_at(x, y);
        let text = me.edit.borrow().text().to_owned();
        utf16_at(&text, i)
    }

    fn stops(&self) -> Vec<usize> {
        let Some(me) = self.0.upgrade() else {
            return Vec::new();
        };
        let e = me.edit.borrow();
        let stops = me.stops.borrow();
        stops.iter().map(|&s| utf16_at(e.text(), s)).collect()
    }

    fn lines(&self) -> Vec<usize> {
        let Some(me) = self.0.upgrade().filter(|me| me.multi()) else {
            return Vec::new();
        };
        let text = me.edit.borrow().text().to_owned();
        let Ok(layout) = me.layout(&text) else {
            return Vec::new();
        };
        let mut starts = Vec::new();
        let mut line = 0.0;
        for &stop in me.stops.borrow().iter() {
            let y = layout.caret(stop, false).y;
            if y > line {
                line = y;
                starts.push(utf16_at(&text, stop));
            }
        }
        starts
    }

    fn words(&self) -> Vec<usize> {
        let Some(me) = self.0.upgrade() else {
            return Vec::new();
        };
        let e = me.edit.borrow();
        let stops = me.stops.borrow();
        e.word_starts(&stops)
            .into_iter()
            .map(|s| utf16_at(e.text(), s))
            .collect()
    }

    fn select(&self, from: usize, to: usize) {
        let Some(me) = self.0.upgrade() else {
            return;
        };
        {
            let mut e = me.edit.borrow_mut();
            let text = e.text().to_owned();
            e.select(byte_at(&text, from), byte_at(&text, to));
        }
        if let Err(e) = me.changed(false) {
            me.cx().ui.report(&e);
        }
    }
}

/// A uniform scale.
fn v3s(k: f32) -> windows_numerics::Vector3 {
    windows_numerics::Vector3 { X: k, Y: k, Z: 1.0 }
}

impl Widget for TextField {
    fn node(&self) -> NodeId {
        self.0.column
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(me.cx());
        me.base.show(tree, scene)?;
        let c = cx.ui.compositor();
        let root = &me.base.root;
        // The plate and the underline, clipped to the box's corners.
        let holder = c.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&holder)?;
        let clip = c.CreateRoundedRectangleGeometry()?;
        clip.SetCornerRadius(v2(radius::SM, radius::SM))?;
        holder.SetClip(&c.CreateGeometricClipWithGeometry(&clip)?)?;
        let plate = Plate::new(&cx, &holder, me.look())?;
        let line = c.CreateSpriteVisual()?;
        line.SetBrush(&c.CreateColorBrushWithColor(ui_color(me.foot()))?)?;
        line.SetOpacity(0.0)?;
        holder.Children()?.InsertAtTop(&line)?;
        let underline = Animated::new(cx.motion(), &line.cast()?)?;
        let icon = if me.search {
            Some(cx.sprite(root, &cx.icon(Icon::Search, me.quiet(), BOX)?, (BOX, BOX))?)
        } else {
            None
        };
        let area = c.CreateContainerVisual()?;
        root.Children()?.InsertAtTop(&area)?;
        let weak = Rc::downgrade(me);
        // Its text scrolls in it.
        let drawing = Drawing::scrolling(
            &cx,
            &area,
            (1.0, 1.0),
            Box::new(move |dc, size| Inner::paint(&weak, dc, size)),
        )?;
        let caret = c.CreateSpriteVisual()?;
        caret.SetBrush(&c.CreateColorBrushWithColor(ui_color(cx.colour(TEXT_PRIMARY)))?)?;
        caret.SetIsVisible(false)?;
        root.Children()?.InsertAtTop(&caret)?;
        // The clear button: a ghost plate and the ×, at its node.
        let clear = c.CreateContainerVisual()?;
        clear.SetSize(v2(FIELD_CLEAR, FIELD_CLEAR))?;
        clear.SetCenterPoint(windows_numerics::Vector3 {
            X: FIELD_CLEAR / 2.0,
            Y: FIELD_CLEAR / 2.0,
            Z: 0.0,
        })?;
        clear.SetOpacity(0.0)?;
        clear.SetScale(v3s(0.5))?;
        root.Children()?.InsertAtTop(&clear)?;
        let clear_plate = Plate::new(&cx, &clear, Look::new(radius::XS, CLEAR, None).flat())?;
        let glyph = 16.0;
        let x = cx.sprite(
            &clear,
            &cx.icon(Icon::X, cx.colour(TEXT_SECONDARY), glyph)?,
            (glyph, glyph),
        )?;
        x.SetOffset(v3((FIELD_CLEAR - glyph) / 2.0, (FIELD_CLEAR - glyph) / 2.0))?;
        let clear_moves = Animated::new(cx.motion(), &clear.cast()?)?;
        // The note: its own visual at its node.
        me.note.show(&cx, tree, scene)?;
        *me.shown.borrow_mut() = Some(Shown {
            plate,
            line,
            underline,
            holder,
            clip,
            icon,
            area,
            drawing,
            caret,
            clear,
            clear_moves,
            clear_plate,
        });
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.base.place(tree)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            let f = me.base.frame();
            let c = tree.absolute(me.clear);
            s.clear.SetOffset(v3(c.x - f.x, c.y - f.y))?;
        }
        me.note.place(me.cx(), tree)?;
        me.arrange()?;
        me.keep_caret()?;
        me.repaint()?;
        me.place_caret()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        map.insert(
            me.base.node,
            Interactive {
                text: true,
                draggable: true,
                cursor: Cursor::Text,
                ..me.base.interactive()
            },
        );
        if me.clear_shown.get() {
            map.insert(
                me.clear,
                Interactive {
                    focusable: false,
                    radius: radius::XS,
                    ..Interactive::default()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let node = me.base.node;
        let hover = |on: bool| -> Result<()> {
            if let Some(s) = me.shown.borrow().as_ref() {
                s.plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match event {
            Event::Hover(n, on) if *n == me.clear => {
                if let Some(s) = me.shown.borrow().as_ref() {
                    s.clear_plate.hover(*on, true)?;
                }
            }
            Event::Press(n, _) if *n == me.clear => {}
            Event::Invoke(n, _) if *n == me.clear => me.clear_all()?,
            Event::Focus(n, on) if *n == node => {
                me.focused.set(*on);
                if *on && window.focus_shown() {
                    me.edit.borrow_mut().select_all();
                }
                if !*on {
                    me.settle(window)?;
                    window.set_caret(None);
                }
                me.restyle()?;
                me.changed(false)?;
                if *on {
                    window.set_caret(self.caret());
                } else {
                    me.left();
                }
            }
            Event::Frame { active, .. } => {
                if me.active.replace(*active) != *active && me.focused.get() {
                    me.changed(false)?;
                    if !*active {
                        me.left();
                    }
                }
                return Ok(false);
            }
            Event::Down(n, (x, y), count) if *n == node => {
                me.settle(window)?;
                me.down_at.set(Some((*x, *y)));
                match count {
                    1 => me.point(*x, *y, false)?,
                    2 => {
                        let i = me.index_at(*x, *y);
                        let stops = me.stops.borrow().clone();
                        me.edit.borrow_mut().select_word(i, &stops);
                        me.changed(false)?;
                    }
                    _ => {
                        me.edit.borrow_mut().select_all();
                        me.changed(false)?;
                    }
                }
                window.set_caret(self.caret());
            }
            Event::DragStart(n) if *n == node => {}
            Event::Drag(n, (dx, dy)) if *n == node => {
                if let Some((x, y)) = me.down_at.get() {
                    me.point(x + dx, y + dy, true)?;
                    window.set_caret(self.caret());
                }
            }
            Event::DragEnd(n, _) if *n == node => me.down_at.set(None),
            Event::Invoke(n, _) if *n == node => {}
            Event::Text(n, text) if *n == node => {
                let edited = me.edit.borrow_mut().insert(text);
                me.after(edited, false)?;
                window.set_caret(self.caret());
            }
            // Assistive technology puts the whole text, as typing it over
            // all of it would.
            Event::SetValue(n, Value::Text(text)) if *n == node => {
                let edited = {
                    let mut e = me.edit.borrow_mut();
                    e.select_all();
                    e.insert(text)
                };
                me.after(edited, true)?;
                window.set_caret(self.caret());
            }
            Event::Compose(n, text, caret) if *n == node => {
                if !text.is_empty() && me.compose.borrow().is_none() {
                    // The composition takes the selection's place.
                    let edited = {
                        let mut e = me.edit.borrow_mut();
                        !e.selection().is_empty() && e.insert("")
                    };
                    if edited {
                        me.changed(true)?;
                    }
                }
                *me.compose.borrow_mut() = (!text.is_empty()).then(|| (text.clone(), *caret));
                me.changed(false)?;
                window.set_caret(self.caret());
            }
            Event::Key(Some(n), chord) if *n == node => {
                let used = me.key(window, *chord)?;
                if used {
                    window.set_caret(self.caret());
                }
                return Ok(used);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Edit, me.label.clone());
        a.value = Some(me.edit.borrow().text().to_owned());
        a.text = Some(Rc::new(View(Weak::clone(&me.me))));
        a.description = match me.note.get() {
            Some(n) => n.text,
            None => me.placeholder.borrow().clone(),
        };
        // Said once: a placeholder that is the label adds nothing.
        if a.description == a.name {
            a.description.clear();
        }
        a.enabled = me.base.enabled();
        out.push(a);
        if me.clear_shown.get() {
            out.push(Access::new(
                me.clear,
                Role::Button,
                me.clear_label.borrow().clone(),
            ));
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
            let on = me.caret_on();
            s.underline.opacity(if on { 1.0 } else { 0.0 }, None)?;
        }
        me.place_caret()
    }
}

/// The clipboard's text (Unicode text; `CF_UNICODETEXT`).
mod clipboard {
    use std::time::Duration;

    use windows::Win32::Foundation::{HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };

    use crate::window::Window;

    const CF_UNICODETEXT: u32 = 13;

    /// Open until dropped.
    struct Open;

    impl Open {
        /// Another program may have it open for a moment (a clipboard
        /// manager, a remote desktop): it is tried a few times.
        fn new(window: &Window) -> Option<Self> {
            const TRIES: u32 = 6;
            for i in 0..TRIES {
                if i > 0 {
                    std::thread::sleep(Duration::from_millis(10));
                }
                // SAFETY: opened here, closed in `drop`.
                if unsafe { OpenClipboard(window.hwnd()) }.is_ok() {
                    return Some(Open);
                }
            }
            None
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: opened by this thread in `new`.
            unsafe {
                let _ = CloseClipboard();
            }
        }
    }

    pub fn get(window: &Window) -> Option<String> {
        let _open = Open::new(window)?;
        // SAFETY: the clipboard is open; the memory is locked while it is
        // read, up to its terminating zero and never past its end.
        unsafe {
            let handle = GetClipboardData(CF_UNICODETEXT).ok()?;
            let global = HGLOBAL(handle.0);
            let p = GlobalLock(global).cast::<u16>();
            if p.is_null() {
                return None;
            }
            let room = GlobalSize(global) / 2;
            let mut len = 0;
            while len < room && *p.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
            let _ = GlobalUnlock(global);
            Some(text)
        }
    }

    /// Whether `text` is on it now.
    pub fn set(window: &Window, text: &str) -> bool {
        let Some(_open) = Open::new(window) else {
            return false;
        };
        let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: the clipboard is open; the memory is allocated movable,
        // filled while locked, and given to the clipboard, which owns it
        // from then on.
        unsafe {
            if EmptyClipboard().is_err() {
                return false;
            }
            let Ok(global) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else {
                return false;
            };
            let p = GlobalLock(global).cast::<u16>();
            if p.is_null() {
                return false;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(global);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(global.0))).is_ok()
        }
    }
}
