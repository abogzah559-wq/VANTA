//! Labels (`02` §7): [`Badge`] (a word on a pill in a tone), [`Chip`] and
//! [`FilterChips`] (filters turned on and off), [`KeyCap`] (a key) and
//! [`Banner`] (a message in the page, with an action).
//!
//! WAI-ARIA: a chip is a toggle button (Enter and Space turn it over); a
//! row of filter chips is a group of them, each a tab stop.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use windows::core::Result;
use windows::UI::Composition::{ContainerVisual, SpriteVisual};

use super::button::{Button, Variant};
use super::{
    centred, muted, neutral, v3, Access, Base, Checked, Context, Drawing, Handler, Look, Pin,
    Plate, Role, Widget, CLEAR,
};
use crate::icon::Icon;
use crate::input::{Event, Interactive};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::icon::BOX;
use crate::tokens::widget::{
    BADGE, BADGE_PAD, BANNER, BANNER_PAD, BUTTON_SMALL, CHIP, CHIP_PAD, CHOICE_GAP, KEY_CAP,
    KEY_CAP_PAD, LABEL_GAP,
};
use crate::tokens::{
    accent_soft, radius, soft, status, Color, BG_BASE, DANGER, FILL_STRONG, INFO, LINE_STRONG,
    LINE_SUBTLE, OK, TEXT_PRIMARY, TEXT_SECONDARY, WARN,
};
use crate::window::Window;

/// What a badge or a banner says about what it marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Accent,
    Ok,
    Warn,
    Danger,
    Info,
}

impl Tone {
    /// Its colour (none for neutral).
    pub(super) fn colour(self, cx: &Context) -> Option<Color> {
        match self {
            Tone::Neutral => None,
            Tone::Accent => Some(cx.accent),
            Tone::Ok => Some(status(OK, cx.theme)),
            Tone::Warn => Some(status(WARN, cx.theme)),
            Tone::Danger => Some(status(DANGER, cx.theme)),
            Tone::Info => Some(status(INFO, cx.theme)),
        }
    }

    /// Its fill: its colour as `accent.soft` has the accent, or
    /// `line.strong`.
    pub(super) fn fill(self, cx: &Context) -> Color {
        match self {
            Tone::Accent => accent_soft(cx.accent, cx.theme),
            _ => self
                .colour(cx)
                .map_or(cx.colour(FILL_STRONG), |c| soft(c, cx.theme)),
        }
    }
}

/// A node that shows without taking input: its visual.
struct Still {
    node: NodeId,
    root: ContainerVisual,
}

impl Still {
    fn new(cx: &Context, node: NodeId) -> Result<Self> {
        Ok(Self {
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
        })
    }
}

// ----------------------------------------------------------------- Badge

/// A word on a pill in a tone (see the module): its text is
/// `text.primary` (`text.secondary` when neutral) so that it reads in both
/// themes; the tone is its fill. [`Badge::outlined`]: a note beside states
/// (what a change waits for), an edge and no fill.
#[derive(Clone)]
pub struct Badge(Rc<BadgeInner>);

struct BadgeInner {
    cx: Rc<Context>,
    still: Still,
    text: String,
    tone: Tone,
    outlined: Cell<bool>,
    /// Read by the row it ends, not by itself ([`Badge::unread`]).
    unread: Cell<bool>,
    shown: RefCell<Option<(SpriteVisual, Drawing)>>,
}

impl Badge {
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, text: &str, tone: Tone) -> Result<Self> {
        let w = cx.measure(text, Style::MICRO) + 2.0 * BADGE_PAD;
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(w.max(BADGE).ceil(), BADGE))),
            Props::default(),
        );
        Ok(Self(Rc::new(BadgeInner {
            still: Still::new(cx, node)?,
            cx: Rc::clone(cx),
            text: text.to_owned(),
            tone,
            outlined: Cell::new(false),
            unread: Cell::new(false),
            shown: RefCell::default(),
        })))
    }

    /// Drawn as an edge in `line.strong` around `text.secondary`, without
    /// a fill: a note that sits beside badges of state and reads as none
    /// of them. Before it is shown.
    pub fn outlined(self) -> Self {
        self.0.outlined.set(true);
        self
    }

    /// Not read by itself: the row it ends reads it as its value
    /// ([`super::frame::SettingRow::fact`]).
    pub fn unread(self) -> Self {
        self.0.unread.set(true);
        self
    }
}

impl Widget for Badge {
    fn node(&self) -> NodeId {
        self.0.still.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        scene.show(tree, me.still.node, &me.still.root)?;
        let r = tree.frame(me.still.node);
        let outlined = me.outlined.get();
        let look = if outlined {
            Look::new(BADGE / 2.0, CLEAR, Some(cx.colour(LINE_STRONG)))
        } else {
            Look::new(BADGE / 2.0, me.tone.fill(&cx), None)
        };
        let plate = cx.layer(&me.still.root, &cx.plate(look, false)?)?;
        let colour = if outlined || me.tone == Tone::Neutral {
            cx.colour(TEXT_SECONDARY)
        } else {
            cx.colour(TEXT_PRIMARY)
        };
        let text = me.text.clone();
        let paint = Rc::clone(&cx);
        let drawing = Drawing::new(
            &cx,
            &me.still.root,
            (r.w, r.h),
            Box::new(move |dc, s| {
                centred(
                    &paint,
                    dc,
                    &text,
                    Style::MICRO,
                    colour,
                    (s.Width / 2.0, s.Height / 2.0),
                )
            }),
        )?;
        *me.shown.borrow_mut() = Some((plate, drawing));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.0.still.node);
        if let Some((_, d)) = self.0.shown.borrow().as_ref() {
            d.resize(&self.0.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        if self.0.unread.get() {
            return;
        }
        out.push(Access::new(
            self.0.still.node,
            Role::Text,
            self.0.text.clone(),
        ));
    }
}

// ------------------------------------------------------------------ Chip

/// A filter that is on or off (see the module). Cloning gives another
/// handle to the same one.
#[derive(Clone)]
pub struct Chip(Rc<ChipInner>);

struct ChipInner {
    base: Base,
    label: String,
    on: Cell<bool>,
    shown: RefCell<Option<(Plate, Drawing)>>,
    on_change: Handler<bool>,
}

impl Chip {
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, label: &str) -> Result<Self> {
        let w = cx.measure(label, Style::BODY) + 2.0 * CHIP_PAD;
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(w.ceil(), CHIP))),
            Props::default(),
        );
        Ok(Self(Rc::new(ChipInner {
            base: Base::new(cx, node, radius::XS)?,
            label: label.to_owned(),
            on: Cell::new(false),
            shown: RefCell::default(),
            on_change: Handler::default(),
        })))
    }

    pub fn on(self, on: bool) -> Self {
        self.0.on.set(on);
        self
    }

    pub fn is_on(&self) -> bool {
        self.0.on.get()
    }

    pub fn on_change(&self, f: impl Fn(bool) + 'static) {
        self.0.on_change.set(f);
    }

    /// Turns it on or off (the app's doing: no change is reported).
    pub fn set_on(&self, on: bool) -> Result<()> {
        self.0.on.set(on);
        self.0.restyle()
    }

    pub fn set_enabled(&self, on: bool) -> Result<()> {
        if self.0.base.set_enabled(on)? {
            self.0.restyle()?;
        }
        Ok(())
    }
}

impl ChipInner {
    fn look(&self) -> Look {
        let cx = &self.base.cx;
        if !self.base.enabled() {
            if self.on.get() {
                // Off, it still shows it is on: the on chip's edge, muted
                // (`02` §5: no accent), as a disabled check box keeps its
                // mark.
                Look::new(radius::XS, cx.colour(FILL_STRONG), Some(muted(cx)))
            } else {
                neutral(cx, radius::XS, false)
            }
        } else if self.on.get() {
            Look::new(
                radius::XS,
                accent_soft(cx.accent, cx.theme),
                Some(cx.accent),
            )
        } else {
            neutral(cx, radius::XS, true)
        }
    }

    fn restyle(&self) -> Result<()> {
        if let Some((plate, drawing)) = self.shown.borrow().as_ref() {
            plate.set_look(&self.base.cx, self.look())?;
            plate.hover(self.base.hovered(), false)?;
            drawing.repaint()?;
        }
        Ok(())
    }
}

impl Widget for Chip {
    fn node(&self) -> NodeId {
        self.0.base.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.base.cx);
        me.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &me.base.root, me.look())?;
        let weak = Rc::downgrade(&self.0);
        let drawing = Drawing::new(
            &cx,
            &me.base.root,
            me.base.size(),
            Box::new(move |dc, s| {
                let Some(me) = weak.upgrade() else {
                    return Ok(());
                };
                let cx = &me.base.cx;
                let colour = if me.base.enabled() {
                    cx.colour(TEXT_PRIMARY)
                } else {
                    muted(cx)
                };
                centred(
                    cx,
                    dc,
                    &me.label,
                    Style::BODY,
                    colour,
                    (s.Width / 2.0, s.Height / 2.0),
                )
            }),
        )?;
        *me.shown.borrow_mut() = Some((plate, drawing));
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        self.0.base.place(tree)?;
        if let Some((_, d)) = self.0.shown.borrow().as_ref() {
            d.resize(&self.0.base.cx, self.0.base.size())?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        map.insert(self.0.base.node, self.0.base.interactive());
    }

    fn input(&self, _window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.base.enabled() {
            return Ok(false);
        }
        let hover = |on: bool| -> Result<()> {
            if let Some((p, _)) = me.shown.borrow().as_ref() {
                p.hover(on, true)?;
            }
            Ok(())
        };
        if me.base.pointer(event, hover)? {
            return Ok(true);
        }
        match *event {
            Event::Invoke(n, _) if n == me.base.node => {
                let on = !me.on.get();
                me.on.set(on);
                me.restyle()?;
                me.on_change.call(on);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::ToggleButton, me.label.clone());
        a.enabled = me.base.enabled();
        a.checked = Some(if me.on.get() {
            Checked::On
        } else {
            Checked::Off
        });
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some((p, _)) = me.shown.borrow().as_ref() {
            p.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

/// A row of chips, each a filter (see the module).
#[derive(Clone)]
pub struct FilterChips(Rc<FilterInner>);

struct FilterInner {
    node: NodeId,
    name: String,
    chips: Vec<Chip>,
    on_change: Handler<Vec<bool>>,
}

impl FilterChips {
    /// A row named `name` of a chip for each of `labels`, those in `on`
    /// on.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        name: &str,
        labels: &[&str],
        on: &[bool],
    ) -> Result<Self> {
        let node = tree.add(
            Kind::Stack(Stack::row().gap(CHOICE_GAP).align(Align::Center)),
            Props::default(),
        );
        let mut chips = Vec::new();
        for (i, &label) in labels.iter().enumerate() {
            let chip = Chip::new(cx, tree, label)?.on(on.get(i).copied().unwrap_or(false));
            tree.append(node, chip.node());
            chips.push(chip);
        }
        let inner = Rc::new(FilterInner {
            node,
            name: name.to_owned(),
            chips,
            on_change: Handler::default(),
        });
        for chip in &inner.chips {
            let weak = Rc::downgrade(&inner);
            chip.on_change(move |_| {
                if let Some(me) = weak.upgrade() {
                    me.on_change
                        .call(me.chips.iter().map(Chip::is_on).collect());
                }
            });
        }
        Ok(Self(inner))
    }

    /// Its chips go on to a next line where the row has no more room
    /// (eight of them on a narrow page, `07` P2). Before it is shown.
    #[must_use]
    pub fn wrap(self, tree: &mut Tree) -> Self {
        tree.set_kind(
            self.0.node,
            Kind::Stack(
                Stack::row()
                    .gap(CHOICE_GAP)
                    .align(Align::Center)
                    .wrap(CHOICE_GAP),
            ),
        );
        self
    }

    pub fn chips(&self) -> &[Chip] {
        &self.0.chips
    }

    /// Runs `f` with which are on when the user turns one over.
    pub fn on_change(&self, f: impl Fn(Vec<bool>) + 'static) {
        self.0.on_change.set(f);
    }
}

impl Widget for FilterChips {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        for c in &self.0.chips {
            c.show(tree, scene)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        for c in &self.0.chips {
            c.place(tree)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        for c in &self.0.chips {
            c.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        for c in &self.0.chips {
            if c.input(window, event)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn access(&self, out: &mut Vec<Access>) {
        out.push(Access::new(self.0.node, Role::Group, self.0.name.clone()));
        for c in &self.0.chips {
            c.access(out);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        for c in &self.0.chips {
            c.pin(pin)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- KeyCap

/// A key, as the window's access keys show them: `micro` text on
/// `text.secondary`.
#[derive(Clone)]
pub struct KeyCap(Rc<KeyInner>);

struct KeyInner {
    cx: Rc<Context>,
    still: Still,
    key: String,
    shown: RefCell<Option<Drawing>>,
}

impl KeyCap {
    pub fn new(cx: &Rc<Context>, tree: &mut Tree, key: &str) -> Result<Self> {
        let w = cx.measure(key, Style::MICRO) + 2.0 * KEY_CAP_PAD;
        let node = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(w.max(KEY_CAP).ceil(), KEY_CAP))),
            Props::default(),
        );
        Ok(Self(Rc::new(KeyInner {
            still: Still::new(cx, node)?,
            cx: Rc::clone(cx),
            key: key.to_owned(),
            shown: RefCell::default(),
        })))
    }
}

impl Widget for KeyCap {
    fn node(&self) -> NodeId {
        self.0.still.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        scene.show(tree, me.still.node, &me.still.root)?;
        let r = tree.frame(me.still.node);
        let look = Look::new(radius::XS, cx.colour(TEXT_SECONDARY), None);
        cx.layer(&me.still.root, &cx.plate(look, false)?)?;
        let key = me.key.clone();
        let paint = Rc::clone(&cx);
        let colour = cx.colour(BG_BASE);
        *me.shown.borrow_mut() = Some(Drawing::new(
            &cx,
            &me.still.root,
            (r.w, r.h),
            Box::new(move |dc, s| {
                centred(
                    &paint,
                    dc,
                    &key,
                    Style::MICRO,
                    colour,
                    (s.Width / 2.0, s.Height / 2.0),
                )
            }),
        )?);
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let r = tree.frame(self.0.still.node);
        if let Some(d) = self.0.shown.borrow().as_ref() {
            d.resize(&self.0.cx, (r.w, r.h))?;
        }
        Ok(())
    }

    fn access(&self, out: &mut Vec<Access>) {
        out.push(Access::new(
            self.0.still.node,
            Role::Text,
            self.0.key.clone(),
        ));
    }
}

// ---------------------------------------------------------------- Banner

/// A message in the page (see the module): its tone's icon, the message,
/// and an action at the end.
#[derive(Clone)]
pub struct Banner(Rc<BannerInner>);

struct BannerInner {
    cx: Rc<Context>,
    still: Still,
    tone: Tone,
    icon: NodeId,
    text_node: NodeId,
    text: String,
    action: Option<Button>,
    shown: RefCell<Option<(SpriteVisual, SpriteVisual, Drawing)>>,
}

impl Banner {
    /// A banner of `tone` (info, warn or danger) saying `text`, with an
    /// action reading `action` (none: no action).
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        tone: Tone,
        text: &str,
        action: Option<&str>,
    ) -> Result<Self> {
        // As high with an action as without: the action's button fills
        // the least height less the padding above and below it.
        let above = (BANNER - BUTTON_SMALL) / 2.0;
        let node = tree.add(
            Kind::Padding(Insets {
                start: BANNER_PAD,
                top: above,
                end: BANNER_PAD,
                bottom: above,
            }),
            Props {
                min: Size::new(0.0, BANNER),
                ..Props::default()
            },
        );
        let row = tree.add(
            Kind::Stack(Stack::row().gap(LABEL_GAP).align(Align::Center)),
            Props::flex(1.0),
        );
        tree.append(node, row);
        let icon = tree.add(
            Kind::Leaf(Leaf::Fixed(Size::new(BOX, BOX))),
            Props::default(),
        );
        tree.append(row, icon);
        let text_node = tree.add(
            Kind::Leaf(cx.text.leaf(text, Style::BODY, cx.para())),
            Props::flex(1.0),
        );
        tree.append(row, text_node);
        let action = match action {
            Some(label) => {
                let b = Button::new(cx, tree, label, Variant::Secondary)?;
                tree.append(row, b.node());
                Some(b)
            }
            None => None,
        };
        Ok(Self(Rc::new(BannerInner {
            still: Still::new(cx, node)?,
            cx: Rc::clone(cx),
            tone,
            icon,
            text_node,
            text: text.to_owned(),
            action,
            shown: RefCell::default(),
        })))
    }

    pub fn action(&self) -> Option<&Button> {
        self.0.action.as_ref()
    }
}

impl BannerInner {
    fn glyph(&self) -> Icon {
        match self.tone {
            Tone::Warn => Icon::TriangleExclamationPoint,
            Tone::Danger => Icon::CircleExclamationPoint,
            Tone::Ok => Icon::CircleCheck,
            Tone::Neutral | Tone::Accent | Tone::Info => Icon::Info,
        }
    }
}

impl Widget for Banner {
    fn node(&self) -> NodeId {
        self.0.still.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        scene.show(tree, me.still.node, &me.still.root)?;
        let look = Look::new(radius::MD, me.tone.fill(&cx), Some(cx.colour(LINE_SUBTLE)));
        let plate = cx.layer(&me.still.root, &cx.plate(look, false)?)?;
        let colour = me
            .tone
            .colour(&cx)
            .unwrap_or_else(|| cx.colour(TEXT_SECONDARY));
        let icon = cx.sprite(
            &me.still.root,
            &cx.icon(me.glyph(), colour, BOX)?,
            (BOX, BOX),
        )?;
        let text = me.text.clone();
        let paint = Rc::clone(&cx);
        let r = tree.frame(me.text_node);
        let drawing = Drawing::new(
            &cx,
            &me.still.root,
            (r.w, r.h),
            Box::new(move |dc, s| {
                // Broken as it was measured; its lines start at the start
                // edge.
                paint
                    .text
                    .layout(&text, Style::BODY, paint.para(), s.Width)?
                    .draw(dc, 0.0, 0.0, paint.colour(TEXT_PRIMARY))
            }),
        )?;
        *me.shown.borrow_mut() = Some((plate, icon, drawing));
        self.place(tree)?;
        if let Some(b) = &me.action {
            b.show(tree, scene)?;
        }
        Ok(())
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let at = tree.absolute(me.still.node);
        if let Some((_, icon, drawing)) = me.shown.borrow().as_ref() {
            let i = tree.absolute(me.icon);
            icon.SetOffset(v3(i.x - at.x, i.y - at.y))?;
            let t = tree.absolute(me.text_node);
            drawing.visual().SetOffset(v3(t.x - at.x, t.y - at.y))?;
            drawing.resize(&me.cx, (t.w, t.h))?;
        }
        if let Some(b) = &me.action {
            b.place(tree)?;
        }
        Ok(())
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        if let Some(b) = &self.0.action {
            b.interactive(map);
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        match &self.0.action {
            Some(b) => b.input(window, event),
            None => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        // Only what needs attention now interrupts (WAI-ARIA).
        let role = match self.0.tone {
            Tone::Warn | Tone::Danger => Role::Alert,
            Tone::Neutral | Tone::Accent | Tone::Info | Tone::Ok => Role::Status,
        };
        out.push(Access::new(self.0.still.node, role, self.0.text.clone()));
        if let Some(b) = &self.0.action {
            b.access(out);
        }
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        match &self.0.action {
            Some(b) => b.pin(pin),
            None => Ok(()),
        }
    }
}
