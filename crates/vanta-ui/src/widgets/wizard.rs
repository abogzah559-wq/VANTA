//! A wizard (`02` §7's stepper wizard: the installer, `03` F5, and the
//! display's calibration, `07` P4): steps in order, one on show at a time,
//! the stepper over it and the actions under it.
//!
//! The stepper: each step a circle ([`STEP`] across) with its name
//! under it, in columns as wide as each other, a line from each circle to
//! the next. A step done is the accent with a check and the step on show
//! the accent with its number (a ticked check box's look); a step ahead is
//! edged as an empty check box, its number `text.secondary`. The lines up
//! to the step on show are the accent, the rest `line.strong`. The name of
//! the step on show is `text.primary`, the others' `text.secondary` (as
//! tabs). It takes no input: the actions move between the steps.
//!
//! The actions, at the end edge under the step: Back (secondary; off on
//! the first step, as Windows' wizards have it) and Next (primary, with
//! the slide arrow, `02` §5), which reads Finish on the last step. The app
//! may hold Next back until a step is done.
//!
//! A step comes in from the side it is reached from (`02` §5: from
//! transparent, 8 DIP, `m.pop`): going on, from the end edge; going back,
//! from the start edge. The step it leaves goes at once, as a disclosure's
//! panel does: a step that left slowly would still take input while it
//! went. Back off on the first step, the focus goes on to Next.
//!
//! UI Automation: the stepper is a progress bar named by the wizard, its
//! range the steps (1 to their count) and its value the name of the step
//! on show.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::ContainerVisual;

use super::button::{Button, Variant};
use super::{
    centred, line, line_height, plate, rect, v2, v3, Access, Context, Drawing, Handler, Pin, Range,
    Role, Widget, CLEAR,
};
use crate::icon::{draw, Icon};
use crate::input::{Event, Interactive};
use crate::layout::{Align, Kind, Leaf, NodeId, Props, Size, Stack, Tree};
use crate::motion::Animated;
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::widget::MARK_GLYPH;
use crate::tokens::wizard::{LINE, LINE_GAP, NAME_GAP, STEP};
use crate::tokens::{space, text_on, LINE_STRONG, TEXT_PRIMARY, TEXT_SECONDARY, TEXT_TERTIARY};
use crate::ui::tell;
use crate::window::Window;

/// What a wizard says (the app's words).
#[derive(Clone, Copy, Debug)]
pub struct WizardWords<'a> {
    /// Its name for assistive technology: what it is for.
    pub name: &'a str,
    /// Its steps' names, in order.
    pub steps: &'a [&'a str],
    pub back: &'a str,
    pub next: &'a str,
    /// Next's words on the last step.
    pub finish: &'a str,
}

/// A wizard (see the module). Cloning gives another handle to the same
/// one.
#[derive(Clone)]
pub struct Wizard(Rc<Inner>);

struct Inner {
    cx: Rc<Context>,
    node: NodeId,
    root: ContainerVisual,
    stepper: NodeId,
    /// Where the panel of the step on show goes.
    slot: NodeId,
    /// Each step's panel: what the app shows in it goes there.
    panels: Vec<NodeId>,
    name: String,
    steps: Vec<String>,
    next_words: String,
    finish_words: String,
    back: Button,
    next: Button,
    step: Cell<usize>,
    shown: RefCell<Option<Shown>>,
    on_step: Handler<usize>,
    on_finish: Handler<()>,
}

struct Shown {
    stepper: Drawing,
    /// What moves each panel's content as it comes in (the scene places
    /// the panel).
    panels: Vec<Animated>,
}

impl Wizard {
    /// A wizard worded by `words`, step `step` on show.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        words: &WizardWords<'_>,
        step: usize,
    ) -> Result<Self> {
        let step = step.min(words.steps.len().saturating_sub(1));
        let node = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[6]).align(Align::Stretch)),
            Props::default(),
        );
        let tall = STEP + NAME_GAP + line_height(cx, Style::BODY);
        let stepper = tree.add(
            Kind::Leaf(Leaf::Measured(Rc::new(move |room: Size| {
                Size::new(room.w.min(10_000.0), tall)
            }))),
            Props::default(),
        );
        tree.append(node, stepper);
        let slot = tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props::default(),
        );
        tree.append(node, slot);
        let panels: Vec<NodeId> = words
            .steps
            .iter()
            .map(|_| {
                tree.add(
                    Kind::Stack(Stack::column().gap(space::SCALE[4]).align(Align::Start)),
                    Props::default(),
                )
            })
            .collect();
        if let Some(&on_show) = panels.get(step) {
            tree.append(slot, on_show);
        }
        let actions = tree.add(
            Kind::Stack(Stack::row().gap(space::SCALE[2]).align(Align::Center)),
            Props::aligned(Align::End, Align::Start),
        );
        tree.append(node, actions);
        let back = Button::new(cx, tree, words.back, Variant::Secondary)?;
        tree.append(actions, back.node());
        let last = step + 1 >= words.steps.len();
        let label = if last { words.finish } else { words.next };
        let next = Button::new(cx, tree, label, Variant::Primary)?.arrow();
        tree.append(actions, next.node());
        back.set_enabled(step > 0)?;
        let inner = Rc::new(Inner {
            cx: Rc::clone(cx),
            node,
            root: cx.ui.compositor().CreateContainerVisual()?,
            stepper,
            slot,
            panels,
            name: words.name.to_owned(),
            steps: words.steps.iter().map(|&s| s.to_owned()).collect(),
            next_words: words.next.to_owned(),
            finish_words: words.finish.to_owned(),
            back,
            next,
            step: Cell::new(step),
            shown: RefCell::default(),
            on_step: Handler::default(),
            on_finish: Handler::default(),
        });
        let weak = Rc::downgrade(&inner);
        inner.back.on_invoke(move || {
            if let Some(me) = weak.upgrade() {
                let at = me.step.get();
                if at > 0 {
                    tell(me.go(at - 1, true));
                }
            }
        });
        let weak = Rc::downgrade(&inner);
        inner.next.on_invoke(move || {
            if let Some(me) = weak.upgrade() {
                let at = me.step.get();
                if at + 1 < me.panels.len() {
                    tell(me.go(at + 1, true));
                } else {
                    me.on_finish.call(());
                }
            }
        });
        Ok(Self(inner))
    }

    /// Where what step `i` shows goes.
    pub fn content(&self, i: usize) -> NodeId {
        self.0.panels[i]
    }

    /// The step on show.
    pub fn step(&self) -> usize {
        self.0.step.get()
    }

    /// Shows step `i` (the app's doing: no change is reported). The app
    /// lays the tree out after it.
    pub fn go(&self, i: usize) -> Result<()> {
        self.0.go(i, false)
    }

    /// Runs `f` with the step the user went to.
    pub fn on_step(&self, f: impl Fn(usize) + 'static) {
        self.0.on_step.set(f);
    }

    /// Runs `f` when the user finishes: Next on the last step.
    pub fn on_finish(&self, f: impl Fn() + 'static) {
        self.0.on_finish.set(move |()| f());
    }

    /// Lets the user go on from the step on show (Next on), or holds them
    /// back until it is done (Next off).
    pub fn set_ready(&self, on: bool) -> Result<()> {
        self.0.next.set_enabled(on)
    }

    pub fn back(&self) -> &Button {
        &self.0.back
    }

    pub fn next(&self) -> &Button {
        &self.0.next
    }
}

impl Inner {
    fn go(self: &Rc<Self>, to: usize, report: bool) -> Result<()> {
        let from = self.step.get();
        if to == from || to >= self.panels.len() {
            return Ok(());
        }
        self.step.set(to);
        let (old, new, slot) = (self.panels[from], self.panels[to], self.slot);
        self.cx.change_tree(move |tree| {
            tree.detach(old);
            tree.append(slot, new);
        });
        self.back.set_enabled(to > 0)?;
        let last = to + 1 == self.panels.len();
        self.next.set_label(if last {
            &self.finish_words
        } else {
            &self.next_words
        })?;
        let coming = match self.shown.borrow().as_ref() {
            Some(s) => {
                s.stepper.repaint()?;
                Some(s.panels[to].clone())
            }
            None => None,
        };
        if let Some(coming) = coming {
            // Going on, it comes from the end edge; going back, from the
            // start edge. It moves once it is where the layout puts it.
            let end = if self.cx.rtl() { -1.0 } else { 1.0 };
            let side = if to > from { end } else { -end };
            self.cx.when_laid_out(move || {
                tell(coming.enter(v2(side, 0.0), 0));
            });
        }
        if report {
            self.on_step.call(to);
        }
        Ok(())
    }

    fn paint(&self, dc: &ID2D1DeviceContext, s: WinSize) -> Result<()> {
        let cx = &self.cx;
        let n = self.steps.len();
        if n == 0 {
            return Ok(());
        }
        let width = s.Width;
        let column = width / n as f32;
        let r = STEP / 2.0;
        let at = self.step.get();
        let accent = cx.accent;
        let on_accent = text_on(accent);
        // Where step `i`'s circle is centred, from the start edge.
        let centre = |i: usize| column * (i as f32 + 0.5);
        for i in 0..n - 1 {
            let a = centre(i) + r + LINE_GAP;
            let b = centre(i + 1) - r - LINE_GAP;
            if b <= a {
                continue;
            }
            let colour = if i < at {
                accent
            } else {
                cx.colour(LINE_STRONG)
            };
            let x = cx.snap(cx.x(a, b - a, width));
            let y = cx.snap(r - LINE / 2.0);
            plate(
                dc,
                rect(x, y, cx.snap(b - a), LINE),
                [LINE / 2.0; 4],
                colour,
                None,
            )?;
        }
        let name_y = STEP + NAME_GAP + line_height(cx, Style::BODY) / 2.0;
        let room = (column - space::SCALE[2]).max(0.0);
        for (i, name) in self.steps.iter().enumerate() {
            let mid = cx.x(centre(i), 0.0, width);
            let circle = rect(cx.snap(mid - r), 0.0, STEP, STEP);
            if i <= at {
                plate(dc, circle, [r; 4], accent, None)?;
            } else {
                plate(dc, circle, [r; 4], CLEAR, Some(cx.colour(TEXT_TERTIARY)))?;
            }
            let mid = cx.snap(mid - r) + r;
            if i < at {
                let g = MARK_GLYPH / 2.0;
                draw(
                    dc,
                    Icon::Check,
                    (mid - g, r - g),
                    MARK_GLYPH,
                    on_accent,
                    cx.direction,
                )?;
            } else {
                let colour = if i == at {
                    on_accent
                } else {
                    cx.colour(TEXT_SECONDARY)
                };
                centred(cx, dc, &(i + 1).to_string(), Style::MICRO, colour, (mid, r))?;
            }
            let colour = cx.colour(if i == at {
                TEXT_PRIMARY
            } else {
                TEXT_SECONDARY
            });
            let w = cx.measure(name, Style::BODY).min(room);
            line(
                cx,
                dc,
                name,
                Style::BODY,
                colour,
                centre(i) - w / 2.0,
                name_y,
                room,
                width,
            )?;
        }
        Ok(())
    }

    /// The stepper's frame in the wizard's.
    fn stepper_frame(&self, tree: &Tree) -> (f32, f32, f32, f32) {
        let at = tree.absolute(self.node);
        let r = tree.absolute(self.stepper);
        (r.x - at.x, r.y - at.y, r.w, r.h)
    }
}

impl Widget for Wizard {
    fn node(&self) -> NodeId {
        self.0.node
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(&me.cx);
        scene.show(tree, me.node, &me.root)?;
        let (x, y, w, h) = me.stepper_frame(tree);
        let weak: Weak<Inner> = Rc::downgrade(me);
        let stepper = Drawing::new(
            &cx,
            &me.root,
            (w, h),
            Box::new(move |dc, s| match weak.upgrade() {
                Some(me) => me.paint(dc, s),
                None => Ok(()),
            }),
        )?;
        stepper.visual().SetOffset(v3(x, y))?;
        // Every step's panel is shown, the ones not on show out of the
        // tree: their visuals go into the wizard's when they are put in.
        let c = cx.ui.compositor();
        let mut panels = Vec::new();
        for &p in &me.panels {
            let visual = c.CreateContainerVisual()?;
            let holds = cx.container(&visual)?;
            scene.show_holding(tree, p, &visual, &holds)?;
            panels.push(Animated::new(cx.motion(), &holds.cast()?)?);
        }
        *me.shown.borrow_mut() = Some(Shown { stepper, panels });
        me.back.show(tree, scene)?;
        me.next.show(tree, scene)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        if let Some(s) = me.shown.borrow().as_ref() {
            let (x, y, w, h) = me.stepper_frame(tree);
            s.stepper.visual().SetOffset(v3(x, y))?;
            s.stepper.resize(&me.cx, (w, h))?;
        }
        me.back.place(tree)?;
        me.next.place(tree)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        self.0.back.interactive(map);
        self.0.next.interactive(map);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        // Back turned off on the first step leaves the map at once, and
        // the focus with it.
        let had = window.focused() == Some(me.back.node());
        if me.back.input(window, event)? {
            if had && me.step.get() == 0 && window.focused().is_none() {
                window.focus(Some(me.next.node()), None);
            }
            return Ok(true);
        }
        me.next.input(window, event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let at = me.step.get();
        let mut a = Access::new(me.stepper, Role::ProgressBar, me.name.clone());
        a.range = Some(Range {
            min: 1.0,
            max: me.steps.len() as f64,
            value: (at + 1) as f64,
            step: 0.0,
        });
        a.value = me.steps.get(at).cloned();
        out.push(a);
        me.back.access(out);
        me.next.access(out);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        self.0.back.pin(pin)?;
        self.0.next.pin(pin)
    }
}
