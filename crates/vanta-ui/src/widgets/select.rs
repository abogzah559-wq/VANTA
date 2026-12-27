//! A select and a combo box (`02` §7).
//!
//! A [`Select`] shows the chosen option, edged like a text field. It opens
//! a list of the options under it ([`Menu::list`]), at least as wide as
//! itself, its options' text where its own starts, on the chosen one.
//! Closed, Up and Down choose the option before or after, Home and End
//! the first and the last, a character the next option that starts with it
//! (type-ahead); Alt+Down or F4 opens the list (as Windows' combo boxes).
//!
//! A [`ComboBox`] is a text field with such a list: what is typed may be
//! any text, and the list shows the options that hold it. Typing opens it;
//! so do its button and Alt+Down, with every option that holds the text.
//! The focus stays in the field: Down and Up move through the list, Enter
//! takes the current option, Escape closes the list (WAI-ARIA's combo box
//! with list autocomplete and manual selection).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::Result;
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::SpriteVisual;

use super::field::TextField;
use super::layer::{Layer, Place};
use super::menu::{Menu, TypeAhead};
use super::{
    input, label_line, line, muted, v3, Access, Base, Context, Drawing, Handler, Look, Pin, Plate,
    Role, Widget, CLEAR,
};
use crate::icon::{draw, Icon};
use crate::input::{By, Chord, Event, Interactive, Key, Mods};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Tree};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::widget::{
    COMBO_BUTTON_END, FIELD, FIELD_CLEAR, FIELD_PAD, ICON_GAP, MENU_ICON, MENU_PAD,
};
use crate::tokens::{radius, Color, TEXT_PRIMARY, TEXT_SECONDARY};
use crate::window::Window;

const F4: Key = Key::f(4);
const ALT: Mods = Mods {
    alt: true,
    ..Mods::NONE
};

/// A select (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Select(Rc<SelectInner>);

struct SelectInner {
    me: Weak<SelectInner>,
    base: Base,
    list: Menu,
    name: String,
    placeholder: RefCell<String>,
    shown: RefCell<Option<(Plate, Drawing)>>,
    typed: RefCell<TypeAhead>,
    changed: Handler<usize>,
}

impl Select {
    /// A select of `options` in `layer`, `chosen` chosen; `name` is what it
    /// is to assistive technology (the app shows its label beside it).
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        name: &str,
        options: &[String],
        chosen: Option<usize>,
    ) -> Result<Self> {
        let node = tree.add(Kind::Leaf(Leaf::Fixed(Size::ZERO)), Props::default());
        let list = Menu::list(cx, layer, tree, name, options)?;
        list.set_chosen(chosen.filter(|&i| i < options.len()))?;
        let base = Base::new(cx, node, radius::SM)?;
        let inner = Rc::new_cyclic(|me| SelectInner {
            me: Weak::clone(me),
            base,
            list,
            name: name.to_owned(),
            placeholder: RefCell::default(),
            shown: RefCell::default(),
            typed: RefCell::default(),
            changed: Handler::default(),
        });
        let weak = Weak::clone(&inner.me);
        tree.set_kind(
            node,
            Kind::Leaf(Leaf::Measured(Rc::new(move |_| {
                weak.upgrade().map_or(Size::ZERO, |m| m.measure())
            }))),
        );
        let weak = Weak::clone(&inner.me);
        inner.list.on_pick(move |p| {
            if let Some(me) = weak.upgrade() {
                me.picked(p.id as usize);
            }
        });
        Ok(Self(inner))
    }

    /// The chosen option's index.
    pub fn chosen(&self) -> Option<usize> {
        self.0.list.chosen()
    }

    /// Chooses option `i` (the app's change: `on_change` is not called).
    pub fn set_chosen(&self, i: Option<usize>) -> Result<()> {
        self.0
            .list
            .set_chosen(i.filter(|&i| i < self.0.list.len()))?;
        self.0.repaint()
    }

    /// What it shows while no option is chosen.
    pub fn set_placeholder(&self, text: &str) -> Result<()> {
        *self.0.placeholder.borrow_mut() = text.to_owned();
        self.0.repaint()
    }

    /// `f` is called with the option the user chose.
    pub fn on_change(&self, f: impl Fn(usize) + 'static) {
        self.0.changed.set(f);
    }

    /// Its list.
    pub fn list(&self) -> &Menu {
        &self.0.list
    }

    pub fn is_open(&self) -> bool {
        self.0.list.is_open()
    }

    /// Opens its list, as a click would (from the keyboard: on the chosen
    /// option, with the focus shown).
    pub fn open(&self, window: &Window, keyboard: bool) {
        self.0.open(window, keyboard);
    }

    pub fn enabled(&self) -> bool {
        self.0.base.enabled()
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
        }
        Ok(())
    }
}

impl SelectInner {
    fn cx(&self) -> &Rc<Context> {
        &self.base.cx
    }

    fn measure(&self) -> Size {
        let cx = self.cx();
        let widest = (0..self.list.len())
            .map(|i| cx.measure(self.list.label(i), Style::BODY))
            .chain([cx.measure(&self.placeholder.borrow(), Style::BODY)])
            .fold(0.0, f32::max);
        Size::new(
            (2.0 * FIELD_PAD + widest + ICON_GAP + MENU_ICON).ceil(),
            FIELD,
        )
    }

    fn look(&self) -> Look {
        input(self.cx(), radius::SM, self.base.enabled())
    }

    fn restyle(&self) -> Result<()> {
        if let Some((plate, _)) = self.shown.borrow().as_ref() {
            plate.set_look(self.cx(), self.look())?;
            plate.hover(self.base.hovered(), true)?;
        }
        self.repaint()
    }

    fn repaint(&self) -> Result<()> {
        if let Some((_, drawing)) = self.shown.borrow().as_ref() {
            drawing.repaint()?;
        }
        Ok(())
    }

    fn paint(&self, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
        let cx = self.cx();
        let (w, h) = (size.Width, size.Height);
        let enabled = self.base.enabled();
        let quiet = if enabled {
            cx.colour(TEXT_SECONDARY)
        } else {
            muted(cx)
        };
        let end = w - FIELD_PAD - MENU_ICON;
        let x = cx.snap(cx.x(end, MENU_ICON, w));
        let top = cx.snap((h - MENU_ICON) / 2.0);
        draw(
            dc,
            Icon::ChevronDown,
            (x, top),
            MENU_ICON,
            quiet,
            cx.direction,
        )?;
        let room = (end - ICON_GAP - FIELD_PAD).max(0.0);
        match self.list.chosen() {
            Some(i) => {
                let colour = if enabled {
                    cx.colour(TEXT_PRIMARY)
                } else {
                    muted(cx)
                };
                let label = self.list.label(i).to_owned();
                label_line(
                    cx,
                    dc,
                    &label,
                    Style::BODY,
                    colour,
                    FIELD_PAD,
                    h / 2.0,
                    room,
                    w,
                )
            }
            None => {
                let text = self.placeholder.borrow().clone();
                line(
                    cx,
                    dc,
                    &text,
                    Style::BODY,
                    quiet,
                    FIELD_PAD,
                    h / 2.0,
                    room,
                    w,
                )
            }
        }
    }

    fn open(&self, window: &Window, keyboard: bool) {
        if !self.base.enabled() || self.list.is_open() {
            return;
        }
        let frame = lined_up(self.base.frame());
        self.list.set_min_width(frame.w);
        self.list.open(window, Place::Below(frame), keyboard);
    }

    /// The user chose option `i`, in the list or with a key.
    fn picked(&self, i: usize) {
        let result = self.list.set_chosen(Some(i)).and_then(|()| self.repaint());
        if let Err(e) = result {
            self.cx().ui.report(&e);
        }
        self.changed.call(i);
    }

    /// Chooses `i` from the keyboard, if it is another option.
    fn key_choose(&self, i: Option<usize>) {
        if let Some(i) = i {
            if self.list.chosen() != Some(i) {
                self.picked(i);
            }
        }
    }

    fn key(&self, window: &Window, chord: Chord) -> Result<bool> {
        let n = self.list.len();
        if n == 0 {
            return Ok(false);
        }
        let at = self.list.chosen();
        if chord.mods == ALT && chord.key == Key::DOWN {
            self.open(window, true);
            return Ok(true);
        }
        if chord.mods != Mods::NONE {
            return Ok(false);
        }
        match chord.key {
            F4 => self.open(window, true),
            Key::DOWN => self.key_choose(Some(at.map_or(0, |i| (i + 1).min(n - 1)))),
            Key::UP => self.key_choose(Some(at.map_or(0, |i| i.saturating_sub(1)))),
            Key::HOME => self.key_choose(Some(0)),
            Key::END => self.key_choose(Some(n - 1)),
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn type_ahead(&self, c: char) {
        let labels: Vec<&str> = (0..self.list.len()).map(|i| self.list.label(i)).collect();
        let to = self
            .typed
            .borrow_mut()
            .find(c, &labels, self.list.chosen(), |_| true);
        self.key_choose(to);
    }
}

impl Widget for Select {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(me.cx());
        me.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &me.base.root, me.look())?;
        let weak = Weak::clone(&me.me);
        let drawing = Drawing::new(
            &cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, size| match weak.upgrade() {
                Some(me) => me.paint(dc, size),
                None => Ok(()),
            }),
        )?;
        *me.shown.borrow_mut() = Some((plate, drawing));
        me.list.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.base.place(tree)?;
        if let Some((_, drawing)) = me.shown.borrow().as_ref() {
            drawing.resize(me.cx(), me.base.size())?;
        }
        me.list.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(self.0.base.node, self.0.base.interactive());
        self.0.list.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if me.list.input(window, event)? {
            return Ok(true);
        }
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some((plate, _)) = me.shown.borrow().as_ref() {
                plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        let node = me.base.node;
        match *event {
            // Assistive technology collapses it as Escape would.
            Event::Invoke(n, By::Automation) if n == node && me.list.is_open() => {
                me.list.close()?;
                Ok(true)
            }
            Event::Invoke(n, by) if n == node => {
                me.open(window, by != By::Pointer);
                Ok(true)
            }
            Event::Key(Some(n), chord) if n == node => me.key(window, chord),
            Event::Char(Some(n), c) if n == node => {
                me.type_ahead(c);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::ComboBox, me.name.clone());
        a.enabled = me.base.enabled();
        a.expanded = Some(me.list.is_open());
        a.value = me.list.chosen().map(|i| me.list.label(i).to_owned());
        out.push(a);
        me.list.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some((plate, _)) = me.shown.borrow().as_ref() {
            plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

/// The frame a field's list opens from: the field's, wider by the list's
/// inside edge on both sides, so that an option's text starts where the
/// field's does (WinUI's combo boxes).
fn lined_up(frame: Rect) -> Rect {
    Rect {
        x: frame.x - MENU_PAD,
        w: frame.w + 2.0 * MENU_PAD,
        ..frame
    }
}

/// A combo box (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct ComboBox(Rc<ComboInner>);

struct ComboInner {
    me: Weak<ComboInner>,
    cx: Rc<Context>,
    field: TextField,
    /// The button at the field's end that opens the list.
    button: Base,
    button_name: RefCell<String>,
    list: Menu,
    shown: RefCell<Option<(Plate, SpriteVisual)>>,
    window: RefCell<Option<Window>>,
    /// Set while it puts a chosen option in the field.
    filling: Cell<bool>,
    changed: Handler<String>,
}

impl ComboBox {
    /// A combo box of `options` in `layer`, named `label` (the app shows
    /// the label beside it), showing `placeholder` while empty.
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        label: &str,
        placeholder: &str,
        options: &[String],
    ) -> Result<Self> {
        let field = TextField::combo(cx, tree, label, placeholder)?;
        let list = Menu::list(cx, layer, tree, label, options)?;
        list.keep_focus_in(field.field_node());
        let leaf = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(FIELD_CLEAR, FIELD_CLEAR))),
            Props::default(),
        );
        // Its chevron where a select's is, `FIELD_PAD` from the end (Windows
        // draws both from one template).
        let holder = tree.add(
            Kind::Padding(Insets {
                start: 0.0,
                top: 0.0,
                end: COMBO_BUTTON_END,
                bottom: 0.0,
            }),
            Props::aligned(Align::End, Align::Center),
        );
        tree.append(holder, leaf);
        tree.append(field.field_node(), holder);
        let button = Base::new(cx, leaf, radius::XS)?;
        let inner = Rc::new_cyclic(|me| ComboInner {
            me: Weak::clone(me),
            cx: Rc::clone(cx),
            field,
            button,
            button_name: RefCell::default(),
            list,
            shown: RefCell::default(),
            window: RefCell::default(),
            filling: Cell::new(false),
            changed: Handler::default(),
        });
        let weak = Weak::clone(&inner.me);
        inner.field.on_change(move |text| {
            if let Some(me) = weak.upgrade() {
                me.typed(text);
            }
        });
        let weak = Weak::clone(&inner.me);
        inner.list.on_pick(move |p| {
            if let Some(me) = weak.upgrade() {
                me.picked(p.id as usize);
            }
        });
        Ok(Self(inner))
    }

    /// The button's name, for assistive technology.
    pub fn name_button(&self, name: &str) {
        *self.0.button_name.borrow_mut() = name.to_owned();
    }

    pub fn text(&self) -> String {
        self.0.field.text()
    }

    /// Puts `text` in the field (the app's change: `on_change` is not
    /// called).
    pub fn set_text(&self, text: &str) -> Result<()> {
        self.0.field.set_text(text)
    }

    /// `f` is called with the text when the user changes it, typing or
    /// choosing an option.
    pub fn on_change(&self, f: impl Fn(String) + 'static) {
        self.0.changed.set(f);
    }

    /// `f` is called with the text when Enter is pressed and no option is
    /// current.
    pub fn on_submit(&self, f: impl Fn(String) + 'static) {
        self.0.field.on_submit(f);
    }

    /// Its field.
    pub fn field(&self) -> &TextField {
        &self.0.field
    }

    /// Turns it on or off: the field and the button that opens the list.
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        me.field.set_enabled(on)?;
        if let Some((_, chevron)) = me.shown.borrow().as_ref() {
            chevron.SetBrush(&me.cx.icon(Icon::ChevronDown, me.quiet(), MENU_ICON)?)?;
        }
        Ok(())
    }

    /// Its list.
    pub fn list(&self) -> &Menu {
        &self.0.list
    }

    pub fn button_node(&self) -> NodeId {
        self.0.button.node
    }

    pub fn is_open(&self) -> bool {
        self.0.list.is_open()
    }

    /// Opens the list with the options that hold the text.
    pub fn open(&self, window: &Window, keyboard: bool) -> Result<()> {
        self.0.open(window, keyboard)
    }
}

impl ComboInner {
    /// The chevron's colour: muted while it is disabled.
    fn quiet(&self) -> Color {
        if self.field.enabled() {
            self.cx.colour(TEXT_SECONDARY)
        } else {
            muted(&self.cx)
        }
    }

    fn holds(text: &str) -> impl Fn(&str) -> bool {
        let text = text.to_lowercase();
        move |label: &str| label.to_lowercase().contains(&text)
    }

    fn open(&self, window: &Window, keyboard: bool) -> Result<()> {
        if !self.field.enabled() {
            return Ok(());
        }
        *self.window.borrow_mut() = Some(window.clone());
        if self.list.filter(Self::holds(&self.field.text())) == 0 {
            // Nothing holds it: every option.
            self.list.filter(|_| true);
        }
        let frame = lined_up(self.field.box_frame());
        self.list.set_min_width(frame.w);
        if !self.list.is_open() {
            self.list.open(window, Place::Below(frame), keyboard);
        }
        if keyboard {
            self.list.step_quietly(1)?;
        }
        Ok(())
    }

    /// The text was typed: the list shows what holds it.
    fn typed(&self, text: String) {
        if !self.filling.get() {
            let shown = self.list.filter(Self::holds(&text));
            let result = if text.is_empty() || shown == 0 {
                self.list.close()
            } else if self.list.is_open() {
                self.list
                    .popup()
                    .move_to(Place::Below(lined_up(self.field.box_frame())));
                Ok(())
            } else {
                match self.window.borrow().clone() {
                    Some(window) => {
                        let frame = self.field.box_frame();
                        self.list.set_min_width(frame.w);
                        self.list
                            .open(&window, Place::Below(lined_up(frame)), false);
                        Ok(())
                    }
                    None => Ok(()),
                }
            };
            if let Err(e) = result {
                self.cx.ui.report(&e);
            }
        }
        self.changed.call(text);
    }

    /// The user chose option `i`: it fills the field.
    fn picked(&self, i: usize) {
        let text = self.list.label(i).to_owned();
        self.filling.set(true);
        let result = self.field.set_text(&text);
        self.filling.set(false);
        if let Err(e) = result {
            self.cx.ui.report(&e);
        }
        self.changed.call(text);
    }

    fn key(&self, window: &Window, chord: Chord) -> Result<bool> {
        let open = self.list.is_open();
        if chord.mods == ALT {
            return match chord.key {
                Key::DOWN => {
                    self.open(window, false)?;
                    Ok(true)
                }
                Key::UP if open => {
                    self.list.close()?;
                    Ok(true)
                }
                _ => Ok(false),
            };
        }
        if chord.mods != Mods::NONE {
            return Ok(false);
        }
        match chord.key {
            Key::DOWN if open => self.list.step_quietly(1)?,
            Key::DOWN => self.open(window, true)?,
            Key::UP if open => self.list.step_quietly(-1)?,
            Key::ENTER if open => {
                if !self.list.choose_current(window)? {
                    self.list.close()?;
                    return Ok(false);
                }
            }
            Key::ESCAPE if open => self.list.close()?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl Widget for ComboBox {
    fn node(&self) -> NodeId {
        self.0.field.node()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        me.field.show(tree, scene)?;
        me.button.show(tree, scene)?;
        let plate = Plate::new(cx, &me.button.root, Look::new(radius::XS, CLEAR, None))?;
        let glyph = MENU_ICON;
        let chevron = cx.sprite(
            &me.button.root,
            &cx.icon(Icon::ChevronDown, me.quiet(), glyph)?,
            (glyph, glyph),
        )?;
        let inset = (FIELD_CLEAR - glyph) / 2.0;
        chevron.SetOffset(v3(inset, inset))?;
        *me.shown.borrow_mut() = Some((plate, chevron));
        me.list.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.field.place(tree)?;
        me.button.place(tree)?;
        me.list.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        me.field.interactive(map);
        if me.field.enabled() {
            map.insert(
                me.button.node,
                Interactive {
                    focusable: false,
                    ..me.button.interactive()
                },
            );
        }
        me.list.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        *me.window.borrow_mut() = Some(window.clone());
        if me.list.input(window, event)? {
            return Ok(true);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some((plate, _)) = me.shown.borrow().as_ref() {
                plate.hover(on, true)?;
            }
            Ok(())
        };
        if me.button.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            // The box itself expands and collapses for assistive
            // technology, as its button does (a click on it only puts the
            // caret).
            Event::Invoke(n, by)
                if n == me.button.node || (n == me.field.field_node() && by == By::Automation) =>
            {
                if me.list.is_open() {
                    me.list.close()?;
                } else {
                    window.focus(Some(me.field.field_node()), None);
                    me.open(window, false)?;
                }
                return Ok(true);
            }
            Event::Key(Some(n), chord)
                if n == me.field.field_node() && me.key(window, chord)? =>
            {
                return Ok(true);
            }
            _ => {}
        }
        me.field.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let from = out.len();
        me.field.access(out);
        if let Some(a) = out[from..]
            .iter_mut()
            .find(|a| a.node == me.field.field_node())
        {
            a.role = Role::ComboBox;
            a.expanded = Some(me.list.is_open());
        }
        if me.field.enabled() {
            out.push(Access::new(
                me.button.node,
                Role::Button,
                me.button_name.borrow().clone(),
            ));
        }
        me.list.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.field.pin(pin)
    }
}
