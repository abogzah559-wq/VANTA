//! Colours (`02` §7): [`ColorSwatchRow`], [`ColorPicker`] and
//! [`ColorButton`].
//!
//! - [`ColorSwatchRow`]: colours to choose one from, as Windows 11's accent
//!   colours: rounded squares (`r.xs`) in a row, the chosen one ringed in
//!   `text.primary` 2 DIP out, a hovered one in `line.strong`. The ring
//!   travels to the next choice with `m.move` (`02` §5), over the others.
//!   WAI-ARIA's radio group: the row is one tab stop,
//!   the colour chosen; the arrows choose along it (the way they point,
//!   right to left too), Home and End go to its ends.
//! - [`ColorPicker`]: a square of saturation (across) and brightness (up)
//!   over a strip of hue, then the colour, a field for its hex (`#RRGGBB`)
//!   and an eyedropper. The square and the strip are composition brushes:
//!   a new hue paints nothing. Their thumbs are white rings edged dark,
//!   which show on any colour. From the keyboard the square takes the
//!   arrows (a hundredth), Page Up and Page Down (a tenth of brightness),
//!   Home and End (the ends of saturation); the strip is a slider of hue.
//!   Right to left the square and the strip are mirrored, as sliders are.
//!   The field takes three or six hex digits, with or without `#`, on
//!   Enter or when it loses the focus; anything else is said under it (its
//!   note) and the colour stays.
//!
//! The eyedropper picks a colour anywhere on the screen. While it is on,
//! and only then, a low-level mouse hook and keyboard hook watch the input:
//! the colour under the pointer shows in the picker as it moves (read at
//! most once a frame); a click of the primary button picks it, a click of
//! the secondary button or Escape gives the colour back as it was. Those
//! clicks and Escape go no further. The hooks only note what came; the
//! work is done on the UI thread's next tick.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use windows::core::{Interface, Result};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC, CLR_INVALID};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    MSLLHOOKSTRUCT, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::UI::Composition::{
    CompositionColorBrush, CompositionLinearGradientBrush, CompositionRoundedRectangleGeometry,
    Compositor, ContainerVisual, ShapeVisual,
};
use windows_numerics::Vector2;

use super::button::{Button, IconButton, Variant};
use super::field::{Level, Note, TextField};
use super::range::keyed;
use super::{
    hooks_allowed, muted, v2, v3, Access, Base, Checked, Context, Handler, Look, Pin, Plate, Range,
    Role, Widget, CLEAR,
};
use crate::icon::Icon;
use crate::input::{By, Event, Interactive, Key, Mods, Value};
use crate::layout::{Align, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, MOVE};
use crate::scene::Scene;
use crate::surface::ui_color;
use crate::tokens::widget::{
    BUTTON_SMALL, FIELD, HOOK_RELEASE, HOOK_TICK, HUE, PICKER, PICKER_GAP, PICKER_THUMB, SWATCH,
    SWATCH_BUTTON, SWATCH_DISABLED, SWATCH_GAP, SWATCH_RING, SWATCH_RING_GAP,
};
use crate::tokens::{picker, radius, space, Color, LINE_STRONG, LINE_SUBTLE, TEXT_PRIMARY};
use crate::ui::tell;
use crate::window::Window;

// ------------------------------------------------------------ the colours

/// A colour by its hue (degrees, 0–360), saturation and value (0–1): what
/// the picker's square and strip show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    /// The colour, opaque.
    pub fn rgb(self) -> Color {
        let h = self.h.rem_euclid(360.0) / 60.0;
        let (s, v) = (self.s.clamp(0.0, 1.0), self.v.clamp(0.0, 1.0));
        let c = v * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = v - c;
        Color {
            r: r + m,
            g: g + m,
            b: b + m,
            a: 1.0,
        }
    }

    /// `c` as hue, saturation and value; a grey (no hue of its own) keeps
    /// `hue`, so that the strip stays where the user left it.
    pub fn of(c: Color, hue: f32) -> Self {
        let max = c.r.max(c.g).max(c.b);
        let min = c.r.min(c.g).min(c.b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            hue
        } else if max == c.r {
            60.0 * ((c.g - c.b) / d).rem_euclid(6.0)
        } else if max == c.g {
            60.0 * ((c.b - c.r) / d + 2.0)
        } else {
            60.0 * ((c.r - c.g) / d + 4.0)
        };
        Self {
            h,
            s: if max > 0.0 { d / max } else { 0.0 },
            v: max,
        }
    }
}

/// A colour's channel as a byte.
fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn from_bytes(r: u8, g: u8, b: u8) -> Color {
    Color {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: 1.0,
    }
}

/// `c` as `#RRGGBB`, upper case.
pub fn to_hex(c: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", byte(c.r), byte(c.g), byte(c.b))
}

/// The colour `text` writes: three or six hex digits, with or without `#`,
/// spaces round it ignored.
pub fn parse_hex(text: &str) -> Option<Color> {
    let t = text.trim();
    let t = t.strip_prefix('#').unwrap_or(t);
    if !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let pair = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
    let one = |i: usize| u8::from_str_radix(&t[i..=i], 16).ok().map(|d| d * 17);
    match t.len() {
        3 => Some(from_bytes(one(0)?, one(1)?, one(2)?)),
        6 => Some(from_bytes(pair(0)?, pair(2)?, pair(4)?)),
        _ => None,
    }
}

/// The colour on the screen at `(x, y)` (physical pixels), as the
/// eyedropper reads it; none where there is no screen.
pub fn screen_colour(x: i32, y: i32) -> Option<Color> {
    // SAFETY: the screen's device context is only read, and released.
    unsafe {
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let c = GetPixel(dc, x, y);
        ReleaseDC(None, dc);
        if c.0 == CLR_INVALID {
            return None;
        }
        let [r, g, b, _] = c.0.to_le_bytes();
        Some(from_bytes(r, g, b))
    }
}

// ------------------------------------------------------------ the swatch row

/// The side of a swatch's node: the swatch and room for its ring.
const NODE: f32 = SWATCH + 2.0 * (SWATCH_RING + SWATCH_RING_GAP);

/// The side of a [`ColorButton`]: its colour and room for its ring.
const BUTTON: f32 = SWATCH_BUTTON + 2.0 * (SWATCH_RING + SWATCH_RING_GAP);

/// What Page Up and Page Down move the hue by, degrees.
const HUE_PAGE: f64 = 10.0;

/// A row of colours, one of them (or none) chosen (see the module).
/// Cloning gives another handle to the same row.
#[derive(Clone)]
pub struct ColorSwatchRow(Rc<RowInner>);

struct RowInner {
    cx: Rc<Context>,
    node: NodeId,
    name: String,
    root: ContainerVisual,
    /// The row's frame: its visual stands there.
    origin: Cell<Rect>,
    swatches: Vec<Swatch>,
    selected: Cell<Option<usize>>,
    ring: RefCell<Option<RingShown>>,
    on_change: Handler<usize>,
}

struct Swatch {
    base: Base,
    colour: Color,
    name: String,
    plate: RefCell<Option<Plate>>,
    /// Its ring in `line.strong`, where the chosen one's goes: shown while
    /// it is hovered and not chosen (`02` §5: hovered, a border turns
    /// `line.strong`; on a colour a border shows only outside it).
    edge: RefCell<Option<ShapeVisual>>,
}

/// A ring round a swatch in `colour`, `side` wide: its visual and its
/// brush.
fn ring(c: &Compositor, colour: Color, side: f32) -> Result<(ShapeVisual, CompositionColorBrush)> {
    let visual = c.CreateShapeVisual()?;
    visual.SetSize(v2(side, side))?;
    let geometry = c.CreateRoundedRectangleGeometry()?;
    let half = SWATCH_RING / 2.0;
    geometry.SetOffset(v2(half, half))?;
    geometry.SetSize(v2(side - SWATCH_RING, side - SWATCH_RING))?;
    let corner = radius::XS + SWATCH_RING_GAP + half;
    geometry.SetCornerRadius(v2(corner, corner))?;
    let brush = c.CreateColorBrushWithColor(ui_color(colour))?;
    let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
    shape.SetStrokeBrush(&brush)?;
    shape.SetStrokeThickness(SWATCH_RING)?;
    visual.Shapes()?.Append(&shape)?;
    visual.SetIsVisible(false)?;
    Ok((visual, brush))
}

struct RingShown {
    visual: ShapeVisual,
    brush: CompositionColorBrush,
    moves: Animated,
}

impl ColorSwatchRow {
    /// A row named `name` of `colours`, each with the name assistive
    /// technology reads; `selected` chosen.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        colours: &[(Color, &str)],
        selected: Option<usize>,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Stack(Stack::row().gap(SWATCH_GAP).align(Align::Center)),
            Props::default(),
        );
        let mut swatches = Vec::new();
        for &(colour, label) in colours {
            let leaf = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(NODE, NODE))),
                Props::default(),
            );
            tree.append(node, leaf);
            swatches.push(Swatch {
                // The window's ring goes round the swatch's ring.
                base: Base::new(cx, leaf, radius::XS + SWATCH_RING + SWATCH_RING_GAP)?,
                colour,
                name: label.to_owned(),
                plate: RefCell::default(),
                edge: RefCell::default(),
            });
        }
        Ok(Self(Rc::new(RowInner {
            root: cx.ui.compositor().CreateContainerVisual()?,
            cx: Rc::clone(cx),
            node,
            name: name.to_owned(),
            origin: Cell::new(Rect::default()),
            selected: Cell::new(selected.filter(|&i| i < swatches.len())),
            swatches,
            ring: RefCell::default(),
            on_change: Handler::default(),
        })))
    }

    pub fn selected(&self) -> Option<usize> {
        self.0.selected.get()
    }

    /// The colour of swatch `i`.
    pub fn colour(&self, i: usize) -> Option<Color> {
        self.0.swatches.get(i).map(|s| s.colour)
    }

    /// The swatches' nodes, in order.
    pub fn swatches(&self) -> Vec<NodeId> {
        self.0.swatches.iter().map(|s| s.base.node).collect()
    }

    /// `f` is called with the swatch the user chooses.
    pub fn on_change(&self, f: impl Fn(usize) + 'static) {
        self.0.on_change.set(f);
    }

    /// Chooses swatch `i`, or none (a colour of the user's own): the app's
    /// doing, not reported.
    pub fn select(&self, i: Option<usize>) -> Result<()> {
        self.0.choose(i, true, false)
    }

    /// Enables or disables the whole row.
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        let mut changed = false;
        for s in &me.swatches {
            changed |= s.base.set_enabled(on)?;
        }
        if changed {
            me.restyle()?;
        }
        Ok(())
    }
}

impl RowInner {
    /// The swatch that takes Tab: the one chosen, else the first enabled.
    fn stop(&self) -> Option<usize> {
        self.selected
            .get()
            .filter(|&i| self.swatches[i].base.enabled())
            .or_else(|| self.swatches.iter().position(|s| s.base.enabled()))
    }

    fn enabled(&self) -> bool {
        self.swatches.iter().any(|s| s.base.enabled())
    }

    /// Where the ring stands round swatch `i`, in the row.
    fn ring_at(&self, i: usize) -> (f32, f32) {
        let o = self.origin.get();
        let f = self.swatches[i].base.frame();
        (f.x - o.x, f.y - o.y)
    }

    /// Shows swatch `k`'s hover ring when it is `hovered`, enabled and not
    /// chosen (the chosen one's ring stands there).
    fn edge(&self, k: usize, hovered: bool) -> Result<()> {
        let s = &self.swatches[k];
        if let Some(e) = s.edge.borrow().as_ref() {
            let on = hovered && s.base.enabled() && self.selected.get() != Some(k);
            e.SetIsVisible(on)?;
        }
        Ok(())
    }

    /// Swatch `i` (or none) is chosen: the ring travels there with `m.move`
    /// when `animate`; `report` it to the app.
    fn choose(&self, i: Option<usize>, animate: bool, report: bool) -> Result<()> {
        let i = i.filter(|&i| i < self.swatches.len());
        let before = self.selected.replace(i);
        for k in [before, i].into_iter().flatten() {
            self.edge(k, self.swatches[k].base.hovered())?;
        }
        if let Some(r) = self.ring.borrow().as_ref() {
            match i {
                Some(i) => {
                    let (x, y) = self.ring_at(i);
                    // From nowhere it stands there at once: it travels only
                    // from another swatch.
                    let spring = (animate && before.is_some()).then_some(MOVE);
                    r.moves.offset(v3(x, y), spring)?;
                    r.visual.SetIsVisible(true)?;
                }
                None => r.visual.SetIsVisible(false)?,
            }
        }
        if before != i {
            self.restyle()?;
            self.cx.remap();
            if let (true, Some(i)) = (report, i) {
                self.on_change.call(i);
            }
        }
        Ok(())
    }

    /// The ring's colour and the swatches' opacity, after a change of what
    /// is enabled or chosen.
    fn restyle(&self) -> Result<()> {
        for s in &self.swatches {
            let opacity = if s.base.enabled() {
                1.0
            } else {
                SWATCH_DISABLED
            };
            s.base.root.SetOpacity(opacity)?;
        }
        if let Some(r) = self.ring.borrow().as_ref() {
            let on = self
                .selected
                .get()
                .is_none_or(|i| self.swatches[i].base.enabled());
            let colour = if on {
                self.cx.colour(TEXT_PRIMARY)
            } else {
                muted(&self.cx)
            };
            r.brush.SetColor(ui_color(colour))?;
        }
        Ok(())
    }

    fn next(&self, i: usize, step: isize) -> usize {
        let n = self.swatches.len() as isize;
        let mut k = i as isize;
        for _ in 0..n {
            k = (k + step).rem_euclid(n);
            if self.swatches[k as usize].base.enabled() {
                return k as usize;
            }
        }
        i
    }
}

impl Widget for ColorSwatchRow {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        scene.show(tree, me.node, &me.root)?;
        me.origin.set(tree.absolute(me.node));
        let c = cx.ui.compositor();
        // The ring: one, travelling, over the swatches (put on top after
        // them) so that it shows all the way.
        let (visual, brush) = ring(c, cx.colour(TEXT_PRIMARY), NODE)?;
        *me.ring.borrow_mut() = Some(RingShown {
            moves: Animated::new(cx.motion(), &visual.cast()?)?,
            visual,
            brush,
        });
        let inset = SWATCH_RING + SWATCH_RING_GAP;
        for s in &me.swatches {
            s.base.show(tree, scene)?;
            let holder = c.CreateContainerVisual()?;
            holder.SetOffset(v3(inset, inset))?;
            holder.SetSize(v2(SWATCH, SWATCH))?;
            s.base.root.Children()?.InsertAtTop(&holder)?;
            // Its colour edged as an input is (a white swatch shows on a
            // light card; a card's own edge is too faint for it); hovered,
            // it lifts away from what would be its text.
            let look = Look::new(radius::XS, s.colour, Some(cx.colour(LINE_STRONG))).flat();
            *s.plate.borrow_mut() = Some(Plate::new(cx, &holder, look)?);
            let (edge, _) = ring(c, cx.colour(LINE_STRONG), NODE)?;
            s.base.root.Children()?.InsertAtTop(&edge)?;
            *s.edge.borrow_mut() = Some(edge);
        }
        if let Some(r) = me.ring.borrow().as_ref() {
            me.root.Children()?.InsertAtTop(&r.visual)?;
        }
        me.restyle()?;
        me.choose(me.selected.get(), false, false)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.origin.set(tree.absolute(me.node));
        for s in &me.swatches {
            s.base.place(tree)?;
        }
        if let (Some(i), Some(r)) = (me.selected.get(), me.ring.borrow().as_ref()) {
            let (x, y) = me.ring_at(i);
            r.moves.offset(v3(x, y), None)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let stop = self.0.stop();
        for (i, s) in self.0.swatches.iter().enumerate() {
            map.insert(
                s.base.node,
                Interactive {
                    focusable: Some(i) == stop,
                    group: Some(self.0.node),
                    enter: false,
                    ..s.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let node = match *event {
            Event::Hover(n, _)
            | Event::Press(n, _)
            | Event::Invoke(n, _)
            | Event::Focus(n, _)
            | Event::Key(Some(n), _) => n,
            _ => return Ok(false),
        };
        let Some(i) = me.swatches.iter().position(|s| s.base.node == node) else {
            return Ok(false);
        };
        let s = &me.swatches[i];
        if !s.base.enabled() {
            return Ok(true);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some(p) = s.plate.borrow().as_ref() {
                p.hover(on, true)?;
            }
            me.edge(i, on)
        };
        if s.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(_, by) => {
                me.choose(Some(i), true, true)?;
                // Clicked, it takes the focus (it was not a tab stop), its
                // ring hidden.
                if by == By::Pointer {
                    window.focus(Some(s.base.node), Some(false));
                }
            }
            Event::Key(_, chord) if chord.mods == Mods::NONE => {
                let rtl = me.cx.rtl();
                let n = me.swatches.len();
                let enabled = |k: usize| me.swatches[k].base.enabled();
                let k = match chord.key {
                    Key::LEFT => me.next(i, if rtl { 1 } else { -1 }),
                    Key::RIGHT => me.next(i, if rtl { -1 } else { 1 }),
                    Key::UP => me.next(i, -1),
                    Key::DOWN => me.next(i, 1),
                    Key::HOME => (0..n).find(|&k| enabled(k)).unwrap_or(i),
                    Key::END => (0..n).rev().find(|&k| enabled(k)).unwrap_or(i),
                    _ => return Ok(false),
                };
                me.choose(Some(k), true, true)?;
                window.focus(Some(me.swatches[k].base.node), Some(true));
            }
            Event::Key(..) => return Ok(false),
            _ => {}
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut group = Access::new(me.node, Role::RadioGroup, me.name.clone());
        group.enabled = me.enabled();
        out.push(group);
        for (i, s) in me.swatches.iter().enumerate() {
            let mut a = Access::new(s.base.node, Role::RadioButton, s.name.clone());
            a.enabled = s.base.enabled();
            a.selected = Some(me.selected.get() == Some(i));
            a.value = Some(to_hex(s.colour));
            out.push(a);
        }
    }

    /// The state shows on the swatch that takes Tab (where the keyboard
    /// and, mostly, the pointer find it).
    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        let Some(i) = me.stop() else {
            return Ok(());
        };
        let s = &me.swatches[i];
        s.base.set_pin(pin)?;
        if let Some(p) = s.plate.borrow().as_ref() {
            p.hover(s.base.hovered(), false)?;
        }
        me.edge(i, s.base.hovered())
    }
}

// ------------------------------------------------------------ the picker

/// What a colour picker's parts are called: the app's words.
pub struct PickerWords<'a> {
    /// The whole picker.
    pub name: &'a str,
    /// The square of saturation and brightness.
    pub square: &'a str,
    pub hue: &'a str,
    /// The hex field's name and what it shows while empty.
    pub hex: &'a str,
    pub hex_hint: &'a str,
    pub eyedropper: &'a str,
    /// The field's note when what was typed is not a colour.
    pub not_a_colour: &'a str,
}

type SquareText = Rc<dyn Fn(f32, f32) -> String>;
type HueText = Rc<dyn Fn(f32) -> String>;

/// A colour picker (see the module). Cloning gives another handle to the
/// same one.
#[derive(Clone)]
pub struct ColorPicker(Rc<PickerInner>);

struct PickerInner {
    cx: Rc<Context>,
    me: Weak<PickerInner>,
    node: NodeId,
    square: Base,
    hue: Base,
    preview: NodeId,
    preview_root: ContainerVisual,
    field: TextField,
    dropper: Button,
    name: String,
    square_name: String,
    hue_name: String,
    not_a_colour: String,
    hsv: Cell<Hsv>,
    /// Where the pointer pressed on the square or the strip, in the window.
    grab: Cell<Option<(f32, f32)>>,
    /// It changed since it was pressed.
    moved: Cell<bool>,
    shown: RefCell<Option<PickerShown>>,
    picking: RefCell<Option<Picking>>,
    square_text: RefCell<SquareText>,
    hue_text: RefCell<HueText>,
    on_change: Handler<Color>,
    on_settle: Handler<Color>,
}

struct PickerShown {
    /// The square's own hue, under its white and black.
    pure: CompositionColorBrush,
    square_clip: CompositionRoundedRectangleGeometry,
    square_knob: Knob,
    hue_knob: Knob,
    preview: CompositionColorBrush,
}

/// A thumb: a white ring edged dark, the colour inside.
pub(super) struct Knob {
    visual: ShapeVisual,
    fill: CompositionColorBrush,
}

impl Knob {
    pub(super) fn new(cx: &Context, parent: &ContainerVisual) -> Result<Self> {
        let c = cx.ui.compositor();
        let k = PICKER_THUMB;
        let visual = c.CreateShapeVisual()?;
        visual.SetSize(v2(k, k))?;
        let mid = k / 2.0;
        let (e, w) = (picker::RING_EDGE_WIDTH, picker::RING_WIDTH);
        let fill = c.CreateColorBrush()?;
        let circle = |radius: f32| -> Result<_> {
            let g = c.CreateEllipseGeometry()?;
            g.SetCenter(v2(mid, mid))?;
            g.SetRadius(v2(radius, radius))?;
            c.CreateSpriteShapeWithGeometry(&g)
        };
        let inside = circle(mid - e - w - e)?;
        inside.SetFillBrush(&fill)?;
        let shapes = visual.Shapes()?;
        shapes.Append(&inside)?;
        // From the outside in: an edge, the ring, an edge.
        for (radius, width, colour) in [
            (mid - e / 2.0, e, picker::RING_EDGE),
            (mid - e - w / 2.0, w, picker::RING),
            (mid - e - w - e / 2.0, e, picker::RING_EDGE),
        ] {
            let s = circle(radius)?;
            s.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(colour))?)?;
            s.SetStrokeThickness(width)?;
            shapes.Append(&s)?;
        }
        parent.Children()?.InsertAtTop(&visual)?;
        Ok(Self { visual, fill })
    }

    /// Its middle at `(x, y)`, showing `colour`.
    pub(super) fn put(&self, cx: &Context, x: f32, y: f32, colour: Color) -> Result<()> {
        let mid = PICKER_THUMB / 2.0;
        self.visual
            .SetOffset(v3(cx.snap(x - mid), cx.snap(y - mid)))?;
        self.fill.SetColor(ui_color(colour))
    }
}

/// The eyedropper while it is on.
struct Picking {
    /// Held: dropped, the hooks are removed (none in a test).
    _hooks: Option<Hooks>,
    /// The colour before it started, given back if it is cancelled.
    before: Hsv,
    /// The last point read, and when the primary or secondary button went
    /// down (waiting for its release to go no further).
    read: Cell<Option<(i32, i32)>>,
    since: Cell<Option<Instant>>,
}

/// The hooks the eyedropper holds while it is on, removed when dropped.
struct Hooks {
    mouse: HHOOK,
    keys: HHOOK,
}

impl Drop for Hooks {
    fn drop(&mut self) {
        // SAFETY: both were installed by this thread and are removed once.
        unsafe {
            let _ = UnhookWindowsHookEx(self.mouse);
            let _ = UnhookWindowsHookEx(self.keys);
        }
        SEEN.with(|s| s.set(Seen::NONE));
    }
}

/// What the hooks saw, for the UI thread's next tick.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen {
    at: Option<(i32, i32)>,
    act: Option<Act>,
    /// The button that picked or cancelled was released.
    released: bool,
}

impl Seen {
    const NONE: Self = Self {
        at: None,
        act: None,
        released: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    /// The primary button, at this point.
    Pick((i32, i32)),
    /// The secondary button.
    Cancel,
    /// Escape.
    Escape,
}

thread_local! {
    static SEEN: Cell<Seen> = const { Cell::new(Seen::NONE) };
}

/// Notes the pointer's moves and takes its clicks while the eyedropper is
/// on.
unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, a low-level mouse hook's lparam points at
        // an MSLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let at = (info.pt.x, info.pt.y);
        let message = wparam.0 as u32;
        let mut s = SEEN.with(Cell::get);
        let taken = match message {
            WM_MOUSEMOVE => {
                s.at = Some(at);
                false
            }
            WM_LBUTTONDOWN => {
                s.at = Some(at);
                s.act.get_or_insert(Act::Pick(at));
                true
            }
            WM_RBUTTONDOWN => {
                s.act.get_or_insert(Act::Cancel);
                true
            }
            WM_LBUTTONUP | WM_RBUTTONUP => {
                s.released = true;
                true
            }
            _ => false,
        };
        SEEN.with(|c| c.set(s));
        if taken {
            return LRESULT(1);
        }
    }
    // SAFETY: passing the event on, as a hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Takes Escape while the eyedropper is on.
unsafe extern "system" fn key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, a low-level keyboard hook's lparam points
        // at a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if info.vkCode == u32::from(Key::ESCAPE.0) {
            let message = wparam.0 as u32;
            if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN) {
                SEEN.with(|c| {
                    let mut s = c.get();
                    s.act.get_or_insert(Act::Escape);
                    c.set(s);
                });
            }
            if matches!(message, WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP) {
                return LRESULT(1);
            }
        }
    }
    // SAFETY: passing the event on, as a hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// What the colour and the eyedropper leave the field.
const FIELD_ROOM: f32 = PICKER - FIELD - BUTTON_SMALL - 2.0 * space::SCALE[2];

impl ColorPicker {
    /// A picker named by `words`, showing `colour`.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        words: &PickerWords,
        colour: Color,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Stack(Stack::column().gap(PICKER_GAP).align(Align::Stretch)),
            Props {
                min: Size::new(PICKER, 0.0),
                max: Size::new(PICKER, f32::INFINITY),
                ..Props::default()
            },
        );
        let square = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(PICKER, PICKER))),
            Props::default(),
        );
        let hue = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(PICKER, PICKER_THUMB))),
            Props::default(),
        );
        let row = tree.add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Start)),
            Props::default(),
        );
        let preview = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(FIELD, FIELD))),
            Props::default(),
        );
        let field = TextField::new(cx, tree, words.hex, words.hex_hint)?.as_code();
        let props = tree.props(field.node());
        tree.set_props(
            field.node(),
            Props {
                min: Size::new(FIELD_ROOM, 0.0),
                max: Size::new(FIELD_ROOM, f32::INFINITY),
                ..props
            },
        );
        field.set_max(7);
        let dropper = IconButton::new(
            cx,
            tree,
            Icon::Pipette,
            words.eyedropper,
            Variant::Secondary,
        )?;
        // The field's note goes under the whole row, as wide as the
        // picker, not squeezed under the field.
        let hex = tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props::default(),
        );
        for n in [square, hue, hex] {
            tree.append(node, n);
        }
        for n in [preview, field.node(), dropper.node()] {
            tree.append(row, n);
        }
        tree.detach(field.note_node());
        tree.append(hex, row);
        tree.append(hex, field.note_node());
        let square = Base::new(cx, square, radius::SM)?;
        // A drag moves the thumb: what is under the pointer stays put.
        square.without_shrink();
        let hue = Base::new(cx, hue, PICKER_THUMB / 2.0)?;
        hue.without_shrink();
        let hsv = Hsv::of(colour, 0.0);
        let preview_root = cx.ui.compositor().CreateContainerVisual()?;
        let inner = Rc::new_cyclic(|me| PickerInner {
            cx: Rc::clone(cx),
            me: Weak::clone(me),
            node,
            square,
            hue,
            preview,
            preview_root,
            field,
            dropper,
            name: words.name.to_owned(),
            square_name: words.square.to_owned(),
            hue_name: words.hue.to_owned(),
            not_a_colour: words.not_a_colour.to_owned(),
            hsv: Cell::new(hsv),
            grab: Cell::new(None),
            moved: Cell::new(false),
            shown: RefCell::default(),
            picking: RefCell::default(),
            square_text: RefCell::new(Rc::new(|s, v| {
                format!("{}, {}", (s * 100.0).round(), (v * 100.0).round())
            })),
            hue_text: RefCell::new(Rc::new(|h| format!("{}", h.round()))),
            on_change: Handler::default(),
            on_settle: Handler::default(),
        });
        inner.field.set_text(&to_hex(colour))?;
        let weak = Rc::downgrade(&inner);
        inner.field.on_submit(move |text| {
            if let Some(me) = weak.upgrade() {
                tell(me.commit(&text));
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.dropper.on_invoke(move || {
            if let Some(me) = weak.upgrade() {
                tell(me.start_picking());
            }
        });
        Ok(Self(inner))
    }

    /// `w` wide instead of [`PICKER`], its field taking what that adds (a
    /// dialog, whose words are wider). Before it is shown.
    #[must_use]
    pub fn wide(self, tree: &mut Tree, w: f32) -> Self {
        let me = &self.0;
        let mut set = |node, w| {
            let mut props = tree.props(node);
            props.min.w = w;
            props.max.w = w;
            tree.set_props(node, props);
        };
        set(me.node, w);
        set(me.square.node, w);
        set(me.hue.node, w);
        set(me.field.node(), w - PICKER + FIELD_ROOM);
        self
    }

    pub fn colour(&self) -> Color {
        self.0.hsv.get().rgb()
    }

    pub fn hsv(&self) -> Hsv {
        self.0.hsv.get()
    }

    /// Shows `colour` (the app's doing: not reported).
    pub fn set_colour(&self, colour: Color) -> Result<()> {
        let me = &self.0;
        me.set(Hsv::of(colour, me.hsv.get().h), false, true)
    }

    /// `f` is called with the colour after each of the user's changes.
    pub fn on_change(&self, f: impl Fn(Color) + 'static) {
        self.0.on_change.set(f);
    }

    /// `f` is told the colour once the user is done moving it: when the
    /// pointer lets go after it moved, after each key, after a colour
    /// written or picked from the screen. For a change too costly to
    /// follow every step.
    pub fn on_settle(&self, f: impl Fn(Color) + 'static) {
        self.0.on_settle.set(f);
    }

    /// What assistive technology reads for the square, from saturation and
    /// brightness (0–1).
    pub fn square_value(self, f: impl Fn(f32, f32) -> String + 'static) -> Self {
        *self.0.square_text.borrow_mut() = Rc::new(f);
        self
    }

    /// What assistive technology reads for the hue, from degrees.
    pub fn hue_value(self, f: impl Fn(f32) -> String + 'static) -> Self {
        *self.0.hue_text.borrow_mut() = Rc::new(f);
        self
    }

    /// The square's, the strip's, the field's and the eyedropper's nodes.
    pub fn parts(&self) -> [NodeId; 4] {
        let me = &self.0;
        [
            me.square.node,
            me.hue.node,
            me.field.field_node(),
            me.dropper.node(),
        ]
    }

    /// The hex field.
    pub fn field(&self) -> &TextField {
        &self.0.field
    }

    /// The eyedropper is on.
    pub fn picking(&self) -> bool {
        self.0.picking.borrow().is_some()
    }

    /// Turns the eyedropper on (its button does).
    pub fn start_picking(&self) -> Result<()> {
        self.0.start_picking()
    }

    /// Turns the eyedropper off: the colour it shows is kept when `keep`,
    /// else the one before it was given back.
    pub fn stop_picking(&self, keep: bool) -> Result<()> {
        self.0.stop_picking(keep)
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if !on {
            me.stop_picking(false)?;
        }
        let a = me.square.set_enabled(on)?;
        let b = me.hue.set_enabled(on)?;
        me.field.set_enabled(on)?;
        me.dropper.set_enabled(on)?;
        if a || b {
            me.fade()?;
        }
        Ok(())
    }
}

impl PickerInner {
    fn rtl(&self) -> bool {
        self.cx.rtl()
    }

    /// Takes `hsv`; `report` it to the app; `field`: show its hex there.
    fn set(&self, hsv: Hsv, report: bool, field: bool) -> Result<()> {
        let hsv = Hsv {
            h: hsv.h.clamp(0.0, 360.0),
            s: hsv.s.clamp(0.0, 1.0),
            v: hsv.v.clamp(0.0, 1.0),
        };
        let before = self.hsv.replace(hsv);
        self.show_colour()?;
        if field {
            let hex = to_hex(hsv.rgb());
            if self.field.text() != hex {
                self.field.set_text(&hex)?;
            }
            self.clear_note();
        }
        if report && before.rgb() != hsv.rgb() {
            self.on_change.call(hsv.rgb());
            if self.grab.get().is_some() {
                self.moved.set(true);
            } else {
                self.on_settle.call(hsv.rgb());
            }
        }
        Ok(())
    }

    /// The pointer let go: a change it made has settled.
    fn let_go(&self) {
        self.grab.set(None);
        if self.moved.replace(false) {
            self.on_settle.call(self.hsv.get().rgb());
        }
    }

    /// The square, the strip, their thumbs and the colour as `hsv` has them.
    fn show_colour(&self) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let hsv = self.hsv.get();
        let pure = Hsv {
            h: hsv.h,
            s: 1.0,
            v: 1.0,
        }
        .rgb();
        s.pure.SetColor(ui_color(pure))?;
        s.preview.SetColor(ui_color(hsv.rgb()))?;
        let (w, h) = self.square.size();
        let across = if self.rtl() { 1.0 - hsv.s } else { hsv.s };
        s.square_knob
            .put(&self.cx, across * w, (1.0 - hsv.v) * h, hsv.rgb())?;
        let (w, h) = self.hue.size();
        let t = hsv.h / 360.0;
        let along = if self.rtl() { 1.0 - t } else { t };
        s.hue_knob.put(&self.cx, along * w, h / 2.0, pure)
    }

    fn clear_note(&self) {
        if self.field.note().is_some() {
            let field = self.field.clone();
            self.cx.change_tree(move |tree| {
                tell(field.set_note(tree, None));
            });
        }
    }

    /// The field's text, on Enter or when it loses the focus.
    fn commit(&self, text: &str) -> Result<()> {
        match parse_hex(text) {
            Some(c) => {
                let hsv = Hsv::of(c, self.hsv.get().h);
                // The text as the field writes it, unless it is that already.
                self.set(hsv, true, true)
            }
            None => {
                let note = Some(Note {
                    level: Level::Danger,
                    text: self.not_a_colour.clone(),
                });
                if self.field.note() != note {
                    let field = self.field.clone();
                    self.cx.change_tree(move |tree| {
                        tell(field.set_note(tree, note));
                    });
                }
                Ok(())
            }
        }
    }

    /// Saturation and value at `p` (in the window) on the square.
    fn square_at(&self, p: (f32, f32)) -> (f32, f32) {
        let (w, h) = self.square.size();
        let l = self.square.local(p);
        let x = (l.0 / w.max(1.0)).clamp(0.0, 1.0);
        let s = if self.rtl() { 1.0 - x } else { x };
        (s, 1.0 - (l.1 / h.max(1.0)).clamp(0.0, 1.0))
    }

    /// The hue at `p` (in the window) on the strip.
    fn hue_at(&self, p: (f32, f32)) -> f32 {
        let (w, _) = self.hue.size();
        let x = (self.hue.local(p).0 / w.max(1.0)).clamp(0.0, 1.0);
        360.0 * if self.rtl() { 1.0 - x } else { x }
    }

    /// The pointer at `p` on the square (`square`) or the strip.
    fn point(&self, square: bool, p: (f32, f32)) -> Result<()> {
        let hsv = self.hsv.get();
        let next = if square {
            let (s, v) = self.square_at(p);
            Hsv { s, v, ..hsv }
        } else {
            Hsv {
                h: self.hue_at(p),
                ..hsv
            }
        };
        self.set(next, true, true)
    }

    /// A key on the square: whether it was one of its keys.
    fn square_key(&self, key: Key) -> Result<bool> {
        let hsv = self.hsv.get();
        let step = 0.01;
        let (ds, dv) = match key {
            Key::LEFT => (if self.rtl() { step } else { -step }, 0.0),
            Key::RIGHT => (if self.rtl() { -step } else { step }, 0.0),
            Key::UP => (0.0, step),
            Key::DOWN => (0.0, -step),
            Key::PAGE_UP => (0.0, 10.0 * step),
            Key::PAGE_DOWN => (0.0, -10.0 * step),
            Key::HOME => (-1.0, 0.0),
            Key::END => (1.0, 0.0),
            _ => return Ok(false),
        };
        // On the hundredths, so that keys come back to where they began.
        let on = |v: f32| ((v * 100.0).round() / 100.0).clamp(0.0, 1.0);
        self.set(
            Hsv {
                s: on(hsv.s + ds),
                v: on(hsv.v + dv),
                ..hsv
            },
            true,
            true,
        )?;
        Ok(true)
    }

    fn hue_range(&self) -> Range {
        Range {
            min: 0.0,
            max: 360.0,
            value: f64::from(self.hsv.get().h),
            step: 1.0,
        }
    }

    /// The square and the strip as enabled or not.
    fn fade(&self) -> Result<()> {
        for b in [&self.square, &self.hue] {
            let opacity = if b.enabled() { 1.0 } else { SWATCH_DISABLED };
            b.root.SetOpacity(opacity)?;
        }
        Ok(())
    }

    fn start_picking(&self) -> Result<()> {
        if self.picking.borrow().is_some() || PICKING.with(Cell::get) {
            return Ok(());
        }
        // Without its hooks (a test) it hears only Escape, from its window.
        let hooks = if hooks_allowed() {
            // SAFETY: the hook procedures are this module's; the module
            // handle is this program's. Both hooks are removed when `Hooks`
            // drops.
            Some(unsafe {
                let module = GetModuleHandleW(None)?;
                let mouse =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(module.into()), 0)?;
                match SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(module.into()), 0) {
                    Ok(keys) => Hooks { mouse, keys },
                    Err(e) => {
                        let _ = UnhookWindowsHookEx(mouse);
                        return Err(e);
                    }
                }
            })
        } else {
            None
        };
        SEEN.with(|s| s.set(Seen::NONE));
        PICKING.with(|p| p.set(true));
        *self.picking.borrow_mut() = Some(Picking {
            _hooks: hooks,
            before: self.hsv.get(),
            read: Cell::new(None),
            since: Cell::new(None),
        });
        self.tick()
    }

    fn stop_picking(&self, keep: bool) -> Result<()> {
        let Some(p) = self.picking.borrow_mut().take() else {
            return Ok(());
        };
        let before = p.before;
        drop(p);
        PICKING.with(|p| p.set(false));
        if keep {
            let now = self.hsv.get();
            // Shown all along; now it is the user's choice.
            self.hsv.set(before);
            self.set(now, true, true)
        } else {
            self.set(before, false, true)
        }
    }

    /// Reads what the hooks saw, once a frame while the eyedropper is on.
    fn tick(&self) -> Result<()> {
        let seen = SEEN.with(Cell::get);
        let (act, read) = {
            let picking = self.picking.borrow();
            let Some(p) = picking.as_ref() else {
                return Ok(());
            };
            if seen.act.is_some() && p.since.get().is_none() {
                p.since.set(Some(Instant::now()));
            }
            let fresh = seen.at.filter(|&at| p.read.get() != Some(at));
            if let Some(at) = fresh {
                p.read.set(Some(at));
            }
            (seen.act, fresh)
        };
        if let Some((x, y)) = read {
            if let Some(c) = screen_colour(x, y) {
                self.set(Hsv::of(c, self.hsv.get().h), false, true)?;
            }
        }
        if let Some(act) = act {
            let waited = self
                .picking
                .borrow()
                .as_ref()
                .and_then(|p| p.since.get())
                .is_some_and(|t| t.elapsed() >= Duration::from_secs_f32(HOOK_RELEASE));
            // A click ends once its button is released (so that the
            // release goes no further either); Escape at once.
            if seen.released || waited || act == Act::Escape {
                return match act {
                    Act::Pick((x, y)) => {
                        if let Some(c) = screen_colour(x, y) {
                            self.set(Hsv::of(c, self.hsv.get().h), false, true)?;
                        }
                        self.stop_picking(true)
                    }
                    Act::Cancel | Act::Escape => self.stop_picking(false),
                };
            }
        }
        let weak = Weak::clone(&self.me);
        self.cx
            .ui
            .after(Duration::from_secs_f32(HOOK_TICK), move || {
                if let Some(me) = weak.upgrade() {
                    tell(me.tick());
                }
            })
    }
}

thread_local! {
    /// An eyedropper is on in this thread (one at a time).
    static PICKING: Cell<bool> = const { Cell::new(false) };
}

impl Drop for PickerInner {
    fn drop(&mut self) {
        if self.picking.get_mut().take().is_some() {
            PICKING.with(|p| p.set(false));
        }
    }
}

impl Widget for ColorPicker {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        let c = cx.ui.compositor();
        let edge = |corner: f32| Look::new(corner, CLEAR, Some(cx.colour(LINE_SUBTLE)));

        // The square: its hue, white toward no saturation, black toward no
        // brightness; clipped to its corners, edged, its thumb on top.
        me.square.show(tree, scene)?;
        let (w, h) = me.square.size();
        let holder = cx.container(&me.square.root)?;
        let square_clip = c.CreateRoundedRectangleGeometry()?;
        square_clip.SetCornerRadius(v2(radius::SM, radius::SM))?;
        square_clip.SetSize(v2(w, h))?;
        holder.SetClip(&c.CreateGeometricClipWithGeometry(&square_clip)?)?;
        let pure = c.CreateColorBrush()?;
        cx.layer(&holder, &pure.cast()?)?;
        let (from, to) = if me.rtl() {
            (v2(1.0, 0.0), v2(0.0, 0.0))
        } else {
            (v2(0.0, 0.0), v2(1.0, 0.0))
        };
        let white = gradient(
            c,
            from,
            to,
            &[
                (0.0, picker::WHITE_END),
                (1.0, picker::WHITE_END.with_alpha(0.0)),
            ],
        )?;
        cx.layer(&holder, &white.cast()?)?;
        let black = gradient(
            c,
            v2(0.0, 0.0),
            v2(0.0, 1.0),
            &[
                (0.0, picker::BLACK_END.with_alpha(0.0)),
                (1.0, picker::BLACK_END),
            ],
        )?;
        cx.layer(&holder, &black.cast()?)?;
        cx.layer(&me.square.root, &cx.plate(edge(radius::SM), false)?)?;
        let square_knob = Knob::new(cx, &me.square.root)?;

        // The strip: every hue, round to red again.
        me.hue.show(tree, scene)?;
        let (w, h) = me.hue.size();
        let bar = c.CreateContainerVisual()?;
        bar.SetOffset(v3(0.0, (h - HUE) / 2.0))?;
        bar.SetSize(v2(w, HUE))?;
        me.hue.root.Children()?.InsertAtTop(&bar)?;
        let bar_clip = c.CreateRoundedRectangleGeometry()?;
        bar_clip.SetCornerRadius(v2(HUE / 2.0, HUE / 2.0))?;
        bar_clip.SetSize(v2(w, HUE))?;
        bar.SetClip(&c.CreateGeometricClipWithGeometry(&bar_clip)?)?;
        let stops: Vec<(f32, Color)> = (0..=6)
            .map(|k| {
                let hue = Hsv {
                    h: 60.0 * k as f32,
                    s: 1.0,
                    v: 1.0,
                };
                (k as f32 / 6.0, hue.rgb())
            })
            .collect();
        let hues = gradient(c, from, to, &stops)?;
        cx.layer(&bar, &hues.cast()?)?;
        cx.layer(&bar, &cx.plate(edge(HUE / 2.0), false)?)?;
        let hue_knob = Knob::new(cx, &me.hue.root)?;

        // The colour, edged.
        scene.show(tree, me.preview, &me.preview_root)?;
        let swatch = cx.container(&me.preview_root)?;
        let preview_clip = c.CreateRoundedRectangleGeometry()?;
        preview_clip.SetCornerRadius(v2(radius::SM, radius::SM))?;
        preview_clip.SetSize(v2(FIELD, FIELD))?;
        swatch.SetClip(&c.CreateGeometricClipWithGeometry(&preview_clip)?)?;
        let preview = c.CreateColorBrush()?;
        cx.layer(&swatch, &preview.cast()?)?;
        cx.layer(&me.preview_root, &cx.plate(edge(radius::SM), false)?)?;

        me.field.show(tree, scene)?;
        me.dropper.show(tree, scene)?;
        *me.shown.borrow_mut() = Some(PickerShown {
            pure,
            square_clip,
            square_knob,
            hue_knob,
            preview,
        });
        me.fade()?;
        me.show_colour()
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.square.place(tree)?;
        me.hue.place(tree)?;
        me.field.place(tree)?;
        me.dropper.place(tree)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            let (w, h) = me.square.size();
            s.square_clip.SetSize(v2(w, h))?;
        }
        me.show_colour()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        for b in [&me.square, &me.hue] {
            map.insert(
                b.node,
                Interactive {
                    draggable: true,
                    ..b.interactive()
                },
            );
        }
        me.field.interactive(map);
        me.dropper.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        // Escape from the window (the hooks take the keyboard's) ends the
        // eyedropper, giving the colour back.
        if me.picking.borrow().is_some() {
            if let Event::Key(_, chord) = *event {
                if chord.key == Key::ESCAPE {
                    me.stop_picking(false)?;
                    return Ok(true);
                }
            }
        }
        if me.field.input(window, event)? {
            if let Event::Focus(n, false) = *event {
                if n == me.field.field_node() {
                    let text = me.field.text();
                    me.commit(&text)?;
                }
            }
            return Ok(true);
        }
        if me.dropper.input(window, event)? {
            return Ok(true);
        }
        let node = match *event {
            Event::Hover(n, _)
            | Event::Press(n, _)
            | Event::Down(n, _, _)
            | Event::Invoke(n, _)
            | Event::Focus(n, _)
            | Event::DragStart(n)
            | Event::Drag(n, _)
            | Event::DragEnd(n, _)
            | Event::Key(Some(n), _)
            | Event::SetValue(n, _) => n,
            _ => return Ok(false),
        };
        let square = if node == me.square.node {
            true
        } else if node == me.hue.node {
            false
        } else {
            return Ok(false);
        };
        let base = if square { &me.square } else { &me.hue };
        if !base.enabled() {
            return Ok(true);
        }
        if base.pointer(event, |_| Ok(()))? {
            if let Event::Press(_, false) = *event {
                me.let_go();
            }
            return Ok(true);
        }
        match *event {
            Event::Down(_, p, _) => {
                me.grab.set(Some(p));
                me.point(square, p)?;
            }
            Event::Drag(_, (dx, dy)) => {
                if let Some((x, y)) = me.grab.get() {
                    me.point(square, (x + dx, y + dy))?;
                }
            }
            Event::DragEnd(..) => me.let_go(),
            Event::Key(_, chord) if chord.mods == Mods::NONE => {
                let taken = if square {
                    me.square_key(chord.key)?
                } else {
                    let r = me.hue_range();
                    match keyed(&r, r.value, chord.key, me.rtl(), HUE_PAGE) {
                        Some(h) => {
                            let hsv = me.hsv.get();
                            me.set(Hsv { h: h as f32, ..hsv }, true, true)?;
                            true
                        }
                        None => false,
                    }
                };
                return Ok(taken);
            }
            // As the keys would: from assistive technology.
            Event::SetValue(_, Value::Number(h)) if !square => {
                let hsv = me.hsv.get();
                me.set(Hsv { h: h as f32, ..hsv }, true, true)?;
            }
            Event::Key(..) => return Ok(false),
            _ => {}
        }
        Ok(true)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let hsv = me.hsv.get();
        let mut group = Access::new(me.node, Role::Group, me.name.clone());
        group.enabled = me.square.enabled();
        out.push(group);
        let mut a = Access::new(me.square.node, Role::Slider, me.square_name.clone());
        a.enabled = me.square.enabled();
        a.value = Some((me.square_text.borrow())(hsv.s, hsv.v));
        out.push(a);
        let mut a = Access::new(me.hue.node, Role::Slider, me.hue_name.clone());
        a.enabled = me.hue.enabled();
        a.range = Some(me.hue_range());
        // Page Up and Page Down move the hue by ten degrees.
        a.page = Some(HUE_PAGE);
        a.value = Some((me.hue_text.borrow())(hsv.h));
        out.push(a);
        me.field.access(out);
        // The eyedropper is a toggle button: on while it picks.
        let at = out.len();
        me.dropper.access(out);
        if let Some(a) = out.get_mut(at) {
            a.role = Role::ToggleButton;
            a.checked = Some(if me.picking.borrow().is_some() {
                Checked::On
            } else {
                Checked::Off
            });
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.square.set_pin(pin)?;
        me.field.pin(pin)?;
        me.dropper.pin(pin)
    }
}

/// A linear gradient from `from` to `to` (in the sprite's own unit
/// square) through `stops` (offset, colour).
fn gradient(
    c: &Compositor,
    from: Vector2,
    to: Vector2,
    stops: &[(f32, Color)],
) -> Result<CompositionLinearGradientBrush> {
    let g = c.CreateLinearGradientBrush()?;
    g.SetStartPoint(from)?;
    g.SetEndPoint(to)?;
    let list = g.ColorStops()?;
    for &(at, colour) in stops {
        list.Append(&c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(colour))?)?;
    }
    Ok(g)
}

// ------------------------------------------------------------ ColorButton

/// What a [`ColorButton`] tells the app when it is pressed: its window,
/// its frame in it and whether the keyboard pressed it (a popover opens
/// there).
pub type Pressed = (Window, Rect, bool);

/// A button that shows a colour, a swatch as a [`ColorSwatchRow`]'s, and
/// opens where it is chosen (one reading's colour among many rows).
/// Hovered, its ring shows in `line.strong`. Cloning gives another handle
/// to the same one.
#[derive(Clone)]
pub struct ColorButton(Rc<ButtonInner>);

struct ButtonInner {
    base: Base,
    colour: Cell<Color>,
    name: String,
    /// What its colour is called, read with its name.
    says: RefCell<String>,
    shown: RefCell<Option<(Plate, ShapeVisual)>>,
    on_press: Handler<Pressed>,
}

impl ColorButton {
    /// A button named `name` showing `colour`, called `says`.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        colour: Color,
        says: &str,
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(BUTTON, BUTTON))),
            Props::default(),
        );
        Ok(Self(Rc::new(ButtonInner {
            base: Base::new(cx, node, radius::XS + SWATCH_RING + SWATCH_RING_GAP)?,
            colour: Cell::new(colour),
            name: name.to_owned(),
            says: RefCell::new(says.to_owned()),
            shown: RefCell::default(),
            on_press: Handler::default(),
        })))
    }

    /// Runs `f` when it is pressed.
    pub fn on_press(&self, f: impl Fn(Pressed) + 'static) {
        self.0.on_press.set(f);
    }

    /// The colour it shows.
    pub fn colour(&self) -> Color {
        self.0.colour.get()
    }

    /// Shows `colour`, called `says`.
    pub fn set_colour(&self, colour: Color, says: &str) -> Result<()> {
        let me = &self.0;
        *me.says.borrow_mut() = says.to_owned();
        if me.colour.replace(colour) != colour {
            if let Some((plate, _)) = me.shown.borrow().as_ref() {
                plate.set_look(&me.base.cx, me.look())?;
            }
        }
        Ok(())
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if me.base.set_enabled(on)? {
            me.base
                .root
                .SetOpacity(if on { 1.0 } else { SWATCH_DISABLED })?;
            if let Some((_, edge)) = me.shown.borrow().as_ref() {
                edge.SetIsVisible(on && me.base.hovered())?;
            }
        }
        Ok(())
    }
}

impl ButtonInner {
    fn look(&self) -> Look {
        let edge = self.base.cx.colour(LINE_STRONG);
        Look::new(radius::XS, self.colour.get(), Some(edge)).flat()
    }
}

impl Widget for ColorButton {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.base.cx;
        me.base.show(tree, scene)?;
        let c = cx.ui.compositor();
        let inset = SWATCH_RING + SWATCH_RING_GAP;
        let holder = c.CreateContainerVisual()?;
        holder.SetOffset(v3(inset, inset))?;
        holder.SetSize(v2(SWATCH_BUTTON, SWATCH_BUTTON))?;
        me.base.root.Children()?.InsertAtTop(&holder)?;
        let plate = Plate::new(cx, &holder, me.look())?;
        let (edge, _) = ring(c, cx.colour(LINE_STRONG), BUTTON)?;
        me.base.root.Children()?.InsertAtTop(&edge)?;
        *me.shown.borrow_mut() = Some((plate, edge));
        me.base.root.SetOpacity(if me.base.enabled() {
            1.0
        } else {
            SWATCH_DISABLED
        })
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree).map(|_| ())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        map.insert(me.base.node, me.base.interactive());
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some((plate, edge)) = me.shown.borrow().as_ref() {
                plate.hover(on, true)?;
                edge.SetIsVisible(on)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, by) if n == me.base.node => {
                me.on_press
                    .call((window.clone(), me.base.frame(), by != By::Pointer));
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Button, me.name.clone());
        a.description = me.says.borrow().clone();
        a.enabled = me.base.enabled();
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some((plate, edge)) = me.shown.borrow().as_ref() {
            plate.hover(me.base.hovered(), false)?;
            edge.SetIsVisible(me.base.hovered())?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: Color, b: Color) -> bool {
        [(a.r, b.r), (a.g, b.g), (a.b, b.b)]
            .iter()
            .all(|(x, y)| (x - y).abs() < 0.5 / 255.0)
    }

    #[test]
    fn hsv_and_rgb_go_both_ways() {
        for (r, g, b) in [
            (255, 0, 0),
            (0, 255, 0),
            (0, 0, 255),
            (124, 108, 255),
            (10, 10, 11),
            (255, 255, 255),
            (0, 0, 0),
            (199, 127, 18),
            (128, 128, 128),
        ] {
            let c = from_bytes(r, g, b);
            let back = Hsv::of(c, 0.0).rgb();
            assert!(close(c, back), "{r} {g} {b}: {back:?}");
        }
    }

    #[test]
    fn the_hues_are_where_the_strip_shows_them() {
        let at = |h: f32| to_hex(Hsv { h, s: 1.0, v: 1.0 }.rgb());
        assert_eq!(at(0.0), format!("#{}", "FF0000"));
        assert_eq!(at(60.0), format!("#{}", "FFFF00"));
        assert_eq!(at(120.0), format!("#{}", "00FF00"));
        assert_eq!(at(180.0), format!("#{}", "00FFFF"));
        assert_eq!(at(240.0), format!("#{}", "0000FF"));
        assert_eq!(at(300.0), format!("#{}", "FF00FF"));
        assert_eq!(at(360.0), at(0.0));
        let grey = Hsv {
            h: 200.0,
            s: 0.0,
            v: 0.5,
        };
        assert_eq!(to_hex(grey.rgb()), format!("#{}", "808080"));
    }

    #[test]
    fn a_grey_keeps_the_hue_it_had() {
        let grey = from_bytes(128, 128, 128);
        assert_eq!(Hsv::of(grey, 200.0).h, 200.0);
        assert_eq!(Hsv::of(grey, 200.0).s, 0.0);
        let black = from_bytes(0, 0, 0);
        assert_eq!(Hsv::of(black, 33.0).h, 33.0);
    }

    #[test]
    fn hex_is_read_as_people_write_it() {
        let violet = Some(from_bytes(124, 108, 255));
        assert_eq!(parse_hex(&format!("#{}", "7C6CFF")), violet);
        assert_eq!(parse_hex("7c6cff"), violet);
        assert_eq!(parse_hex(&format!("  #{}  ", "7C6CFF")), violet);
        assert_eq!(
            parse_hex(&format!("#{}", "F80")),
            Some(from_bytes(255, 136, 0))
        );
        assert_eq!(parse_hex("abc"), Some(from_bytes(170, 187, 204)));
        for bad in [
            "", "#", "#12", "1234", "#12345", "#1234567", "#GGGGGG", "7C 6CFF", "٧C6CFF",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
        assert_eq!(to_hex(from_bytes(124, 108, 255)), format!("#{}", "7C6CFF"));
    }
}
