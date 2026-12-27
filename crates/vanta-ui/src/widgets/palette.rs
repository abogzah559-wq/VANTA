//! A command palette (`02` §8: `Ctrl+K` opens it over the whole window): a
//! search field over what it finds, in a modal surface in the middle of the
//! window (a dialog's: solid, `r.lg`, over the scrim). It is as wide as a
//! dialog at its widest and as high as [`PALETTE_ROWS`] entries, whatever it
//! finds, so it does not move while the user types.
//!
//! The app finds the entries for what is typed, best first
//! ([`Palette::on_find`]); the first [`PALETTE_ROWS`] show, each its title
//! at the start and where it is at the end. With nothing found, the first
//! row says so. The focus stays in the field (WAI-ARIA's combo box): Up and
//! Down move the current entry, round from the ends; Enter chooses it, the
//! first when none is; Escape empties the field, then closes the palette.
//! The pointer makes the entry it rests on current; a click chooses it.
//! Choosing closes the palette, then tells the app ([`Palette::on_pick`]).
//! The current entry sits on the sidebar's pill (`accent.soft`, the
//! accent's bar on its leading edge), which travels to the next with
//! `m.move` (`02` §5, §8).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use windows::core::{Interface, Result};
use windows::Foundation::Size as WinSize;
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::UI::Composition::{ContainerVisual, SpriteVisual};
use windows_numerics::{Vector2, Vector3};

use super::field::TextField;
use super::layer::{Layer, Modality, Place, Popup, Style as PopupStyle};
use super::{line, on_baseline, Access, Base, Context, Drawing, Handler, Look, Role, Widget};
use crate::glass::{Kind as GlassKind, Material};
use crate::input::{Event, Interactive, Key, Mods};
use crate::layout::{Align, Insets, Kind, Leaf, NodeId, Props, Rect, Size, Stack, Tree};
use crate::motion::{Animated, Prop, MOVE};
use crate::scene::Scene;
use crate::text::Style;
use crate::tokens::sidebar::{BAR, BAR_HEIGHT};
use crate::tokens::widget::{DIALOG_MAX, MENU_HINT_GAP, MENU_ITEM, MENU_ITEM_PAD, PALETTE_ROWS};
use crate::tokens::{accent_soft, radius, space, TEXT_PRIMARY, TEXT_SECONDARY};
use crate::ui::tell;
use crate::window::Window;

/// What the palette found: its title, and where it is.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub title: String,
    pub detail: String,
}

type Find = Rc<dyn Fn(&str) -> Vec<Entry>>;

/// A command palette (see the module). Cloning gives another handle to the
/// same one.
#[derive(Clone)]
pub struct Palette(Rc<Inner>);

struct Row {
    node: NodeId,
    base: Base,
    shown: RefCell<Option<Drawing>>,
}

/// The pill under the current entry, its bar, and what moves it.
struct Pill {
    moves: Animated,
    bar: SpriteVisual,
    _pill: SpriteVisual,
}

struct Inner {
    cx: Rc<Context>,
    me: Weak<Inner>,
    popup: Popup,
    field: TextField,
    /// The rows' column, its visual (the pill's), and its frame as last
    /// laid out.
    list: NodeId,
    list_root: ContainerVisual,
    list_frame: Cell<Rect>,
    pill: RefCell<Option<Pill>>,
    rows: Vec<Row>,
    /// Its name and the list's, to assistive technology.
    name: String,
    /// What the first row says when nothing is found.
    nothing: String,
    /// What the first row says before anything is typed.
    hint: String,
    entries: RefCell<Vec<Entry>>,
    /// What was typed when they were found.
    typed: RefCell<String>,
    current: Cell<Option<usize>>,
    find: RefCell<Option<Find>>,
    picked: Handler<usize>,
}

impl Palette {
    /// A palette in `layer`: `name` is its name and its field's, `placeholder`
    /// the field's when empty, `hint` what it says before anything is typed,
    /// `nothing` what it says when nothing is found.
    pub fn new(
        cx: &Rc<Context>,
        layer: &Layer,
        tree: &mut Tree,
        name: &str,
        placeholder: &str,
        hint: &str,
        nothing: &str,
    ) -> Result<Self> {
        let pad = space::CARD_PADDING;
        let column = tree.add(
            Kind::Stack(Stack::column().gap(space::SCALE[2]).align(Align::Stretch)),
            Props {
                min: Size::new(DIALOG_MAX - 2.0 * pad, 0.0),
                ..Props::default()
            },
        );
        // The field as wide as the list under it.
        let field = TextField::search(cx, tree, name, placeholder)?;
        let props = tree.props(field.node());
        tree.set_props(
            field.node(),
            Props {
                align: Some((Align::Stretch, Align::Start)),
                min: Size::new(0.0, props.min.h),
                max: Size::new(f32::INFINITY, props.max.h),
                ..props
            },
        );
        tree.append(column, field.node());
        let list = tree.add(
            Kind::Stack(Stack::column().align(Align::Stretch)),
            Props::default(),
        );
        tree.append(column, list);
        let mut rows = Vec::with_capacity(PALETTE_ROWS);
        for _ in 0..PALETTE_ROWS {
            let node = tree.add(
                Kind::Leaf(Leaf::Fixed(Size::new(0.0, MENU_ITEM))),
                Props::default(),
            );
            tree.append(list, node);
            let base = Base::new(cx, node, radius::SM)?;
            base.without_ring();
            rows.push(Row {
                node,
                base,
                shown: RefCell::default(),
            });
        }
        let popup = Popup::new(
            cx,
            layer,
            tree,
            column,
            PopupStyle {
                pad: Insets::all(pad),
                modality: Modality::Light,
                scrim: true,
                material: Material::new(GlassKind::Solid),
                radius: radius::LG,
                apart: false,
            },
        )?;
        let list_root = cx.ui.compositor().CreateContainerVisual()?;
        let inner = Rc::new_cyclic(|me| Inner {
            cx: Rc::clone(cx),
            me: Weak::clone(me),
            popup,
            field,
            list,
            list_root,
            list_frame: Cell::default(),
            pill: RefCell::default(),
            rows,
            name: name.to_owned(),
            nothing: nothing.to_owned(),
            hint: hint.to_owned(),
            entries: RefCell::default(),
            typed: RefCell::default(),
            current: Cell::new(None),
            find: RefCell::default(),
            picked: Handler::default(),
        });
        let weak = Weak::clone(&inner.me);
        inner.field.on_change(move |text| {
            if let Some(me) = weak.upgrade() {
                tell(me.search(&text));
            }
        });
        let weak = Weak::clone(&inner.me);
        inner.field.on_submit(move |_| {
            if let Some(me) = weak.upgrade() {
                let i = me.current.get().unwrap_or(0);
                tell(me.pick(i));
            }
        });
        Ok(Self(inner))
    }

    /// `f` finds the entries for what is typed, best first.
    pub fn on_find(&self, f: impl Fn(&str) -> Vec<Entry> + 'static) {
        *self.0.find.borrow_mut() = Some(Rc::new(f));
    }

    /// `f` is told which of the entries found was chosen (after the palette
    /// closed).
    pub fn on_pick(&self, f: impl Fn(usize) + 'static) {
        self.0.picked.set(f);
    }

    /// Opens it, empty, its field focused.
    pub fn open(&self, window: &Window) -> Result<()> {
        let me = &self.0;
        me.field.set_text("")?;
        me.search("")?;
        me.popup
            .open(window, Place::Centre, Some(me.field.field_node()), true);
        Ok(())
    }

    pub fn close(&self) -> Result<()> {
        self.0.popup.close()
    }

    pub fn is_open(&self) -> bool {
        self.0.popup.is_open()
    }

    pub fn field(&self) -> &TextField {
        &self.0.field
    }

    /// What it shows now.
    pub fn entries(&self) -> Vec<Entry> {
        self.0.entries.borrow().clone()
    }

    pub fn current(&self) -> Option<usize> {
        self.0.current.get()
    }

    /// Row `i`'s node.
    pub fn row_node(&self, i: usize) -> Option<NodeId> {
        self.0.rows.get(i).map(|r| r.node)
    }
}

impl Inner {
    /// Finds what `text` matches and shows the first of it.
    fn search(&self, text: &str) -> Result<()> {
        let found = match (text.trim().is_empty(), self.find.borrow().clone()) {
            (false, Some(f)) => f(text),
            _ => Vec::new(),
        };
        let shown: Vec<Entry> = found.into_iter().take(self.rows.len()).collect();
        let first = (!shown.is_empty()).then_some(0);
        *self.entries.borrow_mut() = shown;
        *self.typed.borrow_mut() = text.to_owned();
        // The rows take the pointer from now on, and the one it rests over
        // hears so at once: that is not a choice.
        self.cx.remap();
        self.current.set(first);
        for i in 0..self.rows.len() {
            self.redraw(i)?;
        }
        self.move_pill(true)
    }

    fn redraw(&self, i: usize) -> Result<()> {
        if let Some(drawing) = self.rows[i].shown.borrow().as_ref() {
            drawing.repaint()?;
        }
        Ok(())
    }

    /// The pill to the current entry's row, with `m.move` when `animate`
    /// and it shows already; gone with none.
    fn move_pill(&self, animate: bool) -> Result<()> {
        let pill = self.pill.borrow();
        let Some(p) = pill.as_ref() else {
            return Ok(());
        };
        let Some(i) = self.current.get() else {
            return p.moves.opacity(0.0, None);
        };
        let shows = p.moves.target(Prop::Opacity)[0] > 0.5;
        let spring = (animate && shows).then_some(MOVE);
        let list = self.list_frame.get();
        let r = self.rows[i].base.frame();
        p.moves.offset(
            Vector3 {
                X: r.x - list.x,
                Y: r.y - list.y,
                Z: 0.0,
            },
            spring,
        )?;
        p.moves.size(Vector2 { X: r.w, Y: r.h }, spring)?;
        // On the leading edge: the right, right to left.
        p.bar.SetOffset(Vector3 {
            X: if self.cx.rtl() { r.w - BAR } else { 0.0 },
            Y: (r.h - BAR_HEIGHT) / 2.0,
            Z: 0.0,
        })?;
        p.moves.opacity(1.0, None)
    }

    fn set_current(&self, to: Option<usize>) -> Result<()> {
        let was = self.current.replace(to);
        if was != to {
            for i in [was, to].into_iter().flatten() {
                self.redraw(i)?;
            }
            self.move_pill(true)?;
        }
        Ok(())
    }

    /// Up or Down, round from the ends.
    fn step(&self, down: bool) -> Result<()> {
        let n = self.entries.borrow().len();
        if n == 0 {
            return Ok(());
        }
        let to = match (self.current.get(), down) {
            (None, true) => 0,
            (None, false) => n - 1,
            (Some(i), true) => (i + 1) % n,
            (Some(i), false) => (i + n - 1) % n,
        };
        self.set_current(Some(to))
    }

    fn pick(&self, i: usize) -> Result<()> {
        if i >= self.entries.borrow().len() {
            return Ok(());
        }
        self.popup.close()?;
        self.picked.call(i);
        Ok(())
    }

    fn row(&self, n: NodeId) -> Option<usize> {
        self.rows.iter().position(|r| r.node == n)
    }

    /// Row `i`: its entry's title at the start, where it is at the end on
    /// the title's baseline; the first says what to type before anything
    /// is, and when nothing was found.
    fn paint(&self, i: usize, dc: &ID2D1DeviceContext, size: WinSize) -> Result<()> {
        let cx = &self.cx;
        let (w, h) = (size.Width, size.Height);
        let entries = self.entries.borrow();
        let Some(entry) = entries.get(i) else {
            if i == 0 && entries.is_empty() {
                let typed = !self.typed.borrow().trim().is_empty();
                line(
                    cx,
                    dc,
                    if typed { &self.nothing } else { &self.hint },
                    Style::BODY,
                    cx.colour(TEXT_SECONDARY),
                    MENU_ITEM_PAD,
                    h / 2.0,
                    w - 2.0 * MENU_ITEM_PAD,
                    w,
                )?;
            }
            return Ok(());
        };
        let mut end = w - MENU_ITEM_PAD;
        if !entry.detail.is_empty() {
            let dw = cx.measure(&entry.detail, Style::CAPTION).min(w / 2.0);
            end -= dw;
            line(
                cx,
                dc,
                &entry.detail,
                Style::CAPTION,
                cx.colour(TEXT_SECONDARY),
                end,
                on_baseline(
                    cx,
                    &entry.detail,
                    Style::CAPTION,
                    &entry.title,
                    Style::BODY,
                    h / 2.0,
                )?,
                dw,
                w,
            )?;
            end -= MENU_HINT_GAP;
        }
        line(
            cx,
            dc,
            &entry.title,
            Style::BODY,
            cx.colour(TEXT_PRIMARY),
            MENU_ITEM_PAD,
            h / 2.0,
            (end - MENU_ITEM_PAD).max(0.0),
            w,
        )
    }

    fn arrange(&self) -> Result<()> {
        for row in &self.rows {
            if let Some(drawing) = row.shown.borrow().as_ref() {
                drawing.resize(&self.cx, row.base.size())?;
            }
        }
        Ok(())
    }
}

impl Widget for Palette {
    fn node(&self) -> NodeId {
        self.0.popup.surface()
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = &me.cx;
        me.popup.show(tree, scene)?;
        me.field.show(tree, scene)?;
        scene.show(tree, me.list, &me.list_root)?;
        me.list_frame.set(tree.absolute(me.list));
        // The pill, under the rows.
        let pill = cx.ui.compositor().CreateSpriteVisual()?;
        let soft = accent_soft(cx.accent, cx.theme);
        pill.SetBrush(&cx.plate(Look::new(radius::SM, soft, None).flat(), false)?)?;
        pill.SetOpacity(0.0)?;
        me.list_root.Children()?.InsertAtBottom(&pill)?;
        let bar = cx.sprite(
            &pill.cast()?,
            &cx.plate(Look::new(BAR / 2.0, cx.accent, None).flat(), false)?,
            (BAR, BAR_HEIGHT),
        )?;
        *me.pill.borrow_mut() = Some(Pill {
            moves: Animated::new(cx.motion(), &pill.cast()?)?,
            bar,
            _pill: pill,
        });
        for (i, row) in me.rows.iter().enumerate() {
            row.base.show(tree, scene)?;
            let weak = Weak::clone(&me.me);
            let drawing = Drawing::new(
                cx,
                &row.base.root,
                row.base.size(),
                Box::new(move |dc, size| match weak.upgrade() {
                    Some(me) => me.paint(i, dc, size),
                    None => Ok(()),
                }),
            )?;
            *row.shown.borrow_mut() = Some(drawing);
        }
        me.arrange()?;
        me.move_pill(false)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        me.popup.place(tree)?;
        me.field.place(tree)?;
        me.list_frame.set(tree.absolute(me.list));
        for row in &me.rows {
            row.base.place(tree)?;
        }
        me.arrange()?;
        me.move_pill(true)
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        me.popup.interactive(map);
        me.field.interactive(map);
        let n = me.entries.borrow().len();
        for row in me.rows.iter().take(n) {
            map.insert(
                row.node,
                Interactive {
                    // The focus stays in the field.
                    focusable: false,
                    ..row.base.interactive()
                },
            );
        }
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        if !me.popup.is_open() {
            return Ok(false);
        }
        let at_field = |n: Option<NodeId>| n == Some(me.field.field_node());
        match *event {
            Event::Key(at, chord) if at_field(at) && chord.mods == Mods::NONE => {
                if chord.key == Key::DOWN || chord.key == Key::UP {
                    me.step(chord.key == Key::DOWN)?;
                    return Ok(true);
                }
                // Escape with nothing typed closes it (the field empties
                // itself first, then gives Escape back).
                if chord.key == Key::ESCAPE && me.field.text().is_empty() {
                    me.popup.close()?;
                    return Ok(true);
                }
            }
            Event::Hover(n, true) => {
                if let Some(i) = me.row(n) {
                    me.set_current(Some(i))?;
                    return Ok(true);
                }
            }
            Event::Press(n, on) => {
                if let Some(i) = me.row(n) {
                    me.rows[i].base.press(on)?;
                    return Ok(true);
                }
            }
            Event::Invoke(n, _) => {
                if let Some(i) = me.row(n) {
                    me.pick(i)?;
                    return Ok(true);
                }
            }
            _ => {}
        }
        if me.field.input(window, event)? {
            return Ok(true);
        }
        me.popup.input(event)
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        if !me.popup.is_open() {
            return;
        }
        out.push(Access::new(me.popup.frame(), Role::Dialog, me.name.clone()));
        me.field.access(out);
        let entries = me.entries.borrow();
        if entries.is_empty() {
            let typed = !me.typed.borrow().trim().is_empty();
            let says = if typed { &me.nothing } else { &me.hint };
            out.push(Access::new(me.rows[0].node, Role::Text, says.clone()));
            return;
        }
        for (i, (row, e)) in me.rows.iter().zip(entries.iter()).enumerate() {
            let mut a = Access::new(row.node, Role::ListItem, e.title.clone());
            a.description.clone_from(&e.detail);
            a.selected = Some(me.current.get() == Some(i));
            out.push(a);
        }
    }
}
