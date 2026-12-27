//! [`HotkeyField`]: a shortcut, shown as key caps and set by pressing it
//! (`07` P5).
//!
//! A [`FIELD`]-high box, `r.sm`, on the input's plate a text field has,
//! shows the shortcut's keys as caps (as [`KeyCap`](super::status::KeyCap)
//! draws one) from its start edge, or the app's placeholder when there is
//! none. A shortcut reads left to right in any language ("Ctrl+Shift+S"):
//! right to left its caps start at the right edge, in the same order.
//!
//! Clicked, or Enter or Space with the focus, it records: the app's prompt
//! ("Press the new shortcut…") shows inside a ring of `accent` (the focus
//! ring's, 2 px out) that breathes as a wait does (steady with reduced
//! motion), and the keys pressed show as caps while they are held. Enter
//! keeps the last shortcut pressed, as does the focus leaving the field (a
//! click anywhere else, the window losing the foreground); Esc puts the
//! shortcut back as it was; Backspace clears it. Those three are commands
//! only with no modifier held: with one they make a shortcut like any
//! other key.
//!
//! **Any key or combination**: a key (F13–F24, the media keys, the numeric
//! keypad), a modifier on its own (which side of the keyboard it is, so
//! that Right Ctrl can be a push-to-talk key), or the mouse's buttons 4 and
//! 5, with any of Win, Ctrl, Alt and Shift. A low-level keyboard hook and a
//! low-level mouse hook hear them while the field records, and only then:
//! they take every key (Alt+Tab or the Win key do nothing meanwhile) and
//! buttons 4 and 5, and let everything else through. A key the hooks took
//! going down is taken coming up too, even after recording ends (for up to
//! [`HOOK_RELEASE`]), so no program sees a key come up that it never saw
//! go down. The hooks only note what came; the field reads it on the UI
//! thread's next tick. Without its hooks (a test, or Windows refusing them)
//! the field hears the keys its window gets.
//!
//! What a shortcut means (already used by another action, reserved by
//! Windows, held by another program) is the app's to say, in the note under
//! the field, as a text field's.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use windows::core::{Interface, Result, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext;
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, SetForegroundWindow, SetWindowsHookExW,
    UnhookWindowsHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_UP, MSLLHOOKSTRUCT,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_XBUTTONDOWN,
    WM_XBUTTONUP,
};
use windows::UI::Composition::{
    AnimationIterationBehavior, CompositionRoundedRectangleGeometry, CompositionSpriteShape,
    ShapeVisual,
};

use super::field::{Note, NoteLine};
use super::{
    centred, hooks_allowed, input, line, muted, plate, rect, v2, v3, Access, Base, Context,
    Drawing, Handler, Look, Pin, Plate, Role, Widget,
};
use crate::input::{By, Chord, Event, Interactive, Key};
use crate::layout::{Align, Kind, NodeId, Props, Size, Stack, Tree};
use crate::scene::Scene;
use crate::surface::ui_color;
use crate::text::Style;
use crate::tokens::widget::{
    FIELD, FIELD_PAD, FIELD_WIDTH, HOOK_RELEASE, HOOK_TICK, KEY_CAP, KEY_CAP_PAD, WAIT_DIM,
    WAIT_PULSE,
};
use crate::tokens::{focus, radius, space, BG_BASE, TEXT_SECONDARY};
use crate::ui::tell;
use crate::window::Window;

// ------------------------------------------------------------- shortcuts

/// The mouse's button 4 (back) and button 5 (forward), as keys
/// (`VK_XBUTTON1`, `VK_XBUTTON2`).
pub const MOUSE_4: u16 = 0x05;
pub const MOUSE_5: u16 = 0x06;

const BACKSPACE: u16 = Key::BACKSPACE.0;
const ENTER: u16 = Key::ENTER.0;
const ESCAPE: u16 = Key::ESCAPE.0;
/// What Windows sends for a character typed by a program, not a key.
const PACKET: u16 = 0xE7;

/// A shortcut: the modifiers held and the key pressed with them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Hotkey {
    pub win: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// The key's virtual-key code: which side, for a modifier pressed on
    /// its own (`VK_RCONTROL`); [`MOUSE_4`] and [`MOUSE_5`] for the mouse's
    /// buttons.
    pub key: u16,
}

/// One cap of a shortcut, for the app to name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cap {
    Win,
    Ctrl,
    Alt,
    Shift,
    /// A key's virtual-key code (see [`Hotkey::key`]).
    Key(u16),
}

impl Hotkey {
    /// `key` with no modifier.
    pub const fn new(key: u16) -> Self {
        Self {
            win: false,
            ctrl: false,
            alt: false,
            shift: false,
            key,
        }
    }

    pub const fn win(self) -> Self {
        Self { win: true, ..self }
    }

    pub const fn ctrl(self) -> Self {
        Self { ctrl: true, ..self }
    }

    pub const fn alt(self) -> Self {
        Self { alt: true, ..self }
    }

    pub const fn shift(self) -> Self {
        Self {
            shift: true,
            ..self
        }
    }

    /// Its caps in the order Windows writes them: Win, Ctrl, Alt, Shift,
    /// then the key.
    pub fn caps(self) -> Vec<Cap> {
        let mut caps = held_caps(self.win, self.ctrl, self.alt, self.shift);
        caps.push(Cap::Key(self.key));
        caps
    }
}

/// The modifiers' caps, in Windows' order.
fn held_caps(win: bool, ctrl: bool, alt: bool, shift: bool) -> Vec<Cap> {
    [
        (win, Cap::Win),
        (ctrl, Cap::Ctrl),
        (alt, Cap::Alt),
        (shift, Cap::Shift),
    ]
    .into_iter()
    .filter_map(|(on, cap)| on.then_some(cap))
    .collect()
}

/// The modifier a key is, either side.
fn modifier(vk: u16) -> Option<Cap> {
    match vk {
        0x5B | 0x5C => Some(Cap::Win),
        0x11 | 0xA2 | 0xA3 => Some(Cap::Ctrl),
        0x12 | 0xA4 | 0xA5 => Some(Cap::Alt),
        0x10 | 0xA0 | 0xA1 => Some(Cap::Shift),
        _ => None,
    }
}

/// `hotkey` with the modifier `cap` held too.
fn with(hotkey: Hotkey, cap: Cap) -> Hotkey {
    match cap {
        Cap::Win => hotkey.win(),
        Cap::Ctrl => hotkey.ctrl(),
        Cap::Alt => hotkey.alt(),
        Cap::Shift => hotkey.shift(),
        Cap::Key(_) => hotkey,
    }
}

// ------------------------------------------------------------- recording

/// What a key does while the field records, besides making a shortcut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    /// Enter, or the focus leaving: the last shortcut pressed stays.
    Keep,
    /// Esc: the shortcut as it was.
    Cancel,
    /// Backspace: no shortcut.
    Clear,
}

/// What the keys pressed while recording add up to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Recorder {
    /// Keys down now (which side, for modifiers), in the order they went
    /// down.
    down: Vec<u16>,
    /// The modifiers pressed since every key was last up, in order.
    mods: Vec<u16>,
    /// A key other than a modifier went down since then.
    took: bool,
    /// The last whole shortcut pressed: what Enter keeps.
    caught: Option<Hotkey>,
}

/// What the field shows while recording.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Heard {
    /// Nothing yet: the prompt.
    Nothing,
    /// Modifiers held, no key yet.
    Held(Vec<Cap>),
    Caught(Hotkey),
}

impl Recorder {
    /// The modifiers held now, as a shortcut's.
    fn held(&self) -> Hotkey {
        self.down
            .iter()
            .filter_map(|&k| modifier(k))
            .fold(Hotkey::default(), with)
    }

    /// `vk` went down (again, when held): the command it is, if it is one.
    fn down(&mut self, vk: u16) -> Option<Command> {
        if modifier(vk).is_some() {
            if !self.down.contains(&vk) {
                self.down.push(vk);
            }
            if !self.mods.contains(&vk) {
                self.mods.push(vk);
            }
            return None;
        }
        let held = self.held();
        if held == Hotkey::default() {
            match vk {
                ENTER => return Some(Command::Keep),
                ESCAPE => return Some(Command::Cancel),
                BACKSPACE => return Some(Command::Clear),
                _ => {}
            }
        }
        if !self.down.contains(&vk) {
            self.down.push(vk);
        }
        self.took = true;
        self.caught = Some(Hotkey { key: vk, ..held });
        None
    }

    /// `vk` came up. Modifiers pressed and let go with no other key are a
    /// shortcut of their own: the last one pressed is its key.
    fn up(&mut self, vk: u16) {
        self.down.retain(|&k| k != vk);
        if !self.down.is_empty() {
            return;
        }
        if !self.took {
            if let Some((&last, rest)) = self.mods.split_last() {
                let held = rest
                    .iter()
                    .filter_map(|&k| modifier(k))
                    .fold(Hotkey::new(last), with);
                self.caught = Some(held);
            }
        }
        self.mods.clear();
        self.took = false;
    }

    /// A chord the window heard (without the hooks): no Win key, no
    /// modifier on its own.
    fn chord(&mut self, chord: Chord) -> Option<Command> {
        let m = chord.mods;
        let plain = !m.ctrl && !m.alt && !m.shift;
        match chord.key.0 {
            ENTER if plain => return Some(Command::Keep),
            ESCAPE if plain => return Some(Command::Cancel),
            BACKSPACE if plain => return Some(Command::Clear),
            _ => {}
        }
        self.caught = Some(Hotkey {
            win: false,
            ctrl: m.ctrl,
            alt: m.alt,
            shift: m.shift,
            key: chord.key.0,
        });
        None
    }

    fn heard(&self) -> Heard {
        let held = self.held();
        if !self.took && held != Hotkey::default() {
            return Heard::Held(held_caps(held.win, held.ctrl, held.alt, held.shift));
        }
        match self.caught {
            Some(h) => Heard::Caught(h),
            None => Heard::Nothing,
        }
    }
}

// ----------------------------------------------------------------- hooks

thread_local! {
    /// A field of this thread records: the hooks take every key.
    static RECORDING: Cell<bool> = const { Cell::new(false) };
    /// The keys the hooks took going down, to take them coming up.
    static HELD: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
    /// What the hooks heard for the field: (key, down), in order.
    static HEARD: RefCell<Vec<(u16, bool)>> = const { RefCell::new(Vec::new()) };
    /// Where a button of the mouse last went down while recording (screen
    /// pixels).
    static CLICK: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    /// How many pairs of hooks this thread holds.
    static HOOKED: Cell<u32> = const { Cell::new(0) };
}

/// What the hooks do with `vk` going down or coming up: whether they take
/// it (it goes no further).
fn take(vk: u16, down: bool) -> bool {
    if vk == PACKET {
        return false;
    }
    let recording = RECORDING.with(Cell::get);
    if down {
        if !recording {
            return false;
        }
        HELD.with(|h| {
            let mut h = h.borrow_mut();
            if !h.contains(&vk) {
                h.push(vk);
            }
        });
        HEARD.with(|h| h.borrow_mut().push((vk, true)));
        return true;
    }
    let had = HELD.with(|h| {
        let mut h = h.borrow_mut();
        let had = h.contains(&vk);
        h.retain(|&k| k != vk);
        had
    });
    if recording {
        HEARD.with(|h| h.borrow_mut().push((vk, false)));
    }
    had
}

/// Feeds the recording field `vk` going down or coming up as the hooks do
/// (a test presses no key): whether the hooks would take it.
#[doc(hidden)]
pub fn hear(vk: u16, down: bool) -> bool {
    take(vk, down)
}

/// Whether this thread holds the hooks now.
pub fn hooked() -> bool {
    HOOKED.with(Cell::get) > 0
}

/// Every key while a field records.
unsafe extern "system" fn key_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, a low-level keyboard hook's lparam points
        // at a KBDLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let down = info.flags.0 & LLKHF_UP.0 == 0;
        if take(info.vkCode as u16, down) {
            return LRESULT(1);
        }
    }
    // SAFETY: passing the event on, as a hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The mouse's buttons 4 and 5 while a field records; where the others go
/// down (they go on).
unsafe extern "system" fn mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, a low-level mouse hook's lparam points at
        // an MSLLHOOKSTRUCT.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        let message = wparam.0 as u32;
        match message {
            WM_XBUTTONDOWN | WM_XBUTTONUP => {
                // The high word says which: 1 is button 4, 2 button 5.
                let key = if info.mouseData >> 16 == 1 {
                    MOUSE_4
                } else {
                    MOUSE_5
                };
                if take(key, message == WM_XBUTTONDOWN) {
                    return LRESULT(1);
                }
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN if RECORDING.with(Cell::get) => {
                CLICK.with(|c| c.set(Some((info.pt.x, info.pt.y))));
            }
            _ => {}
        }
    }
    // SAFETY: passing the event on, as a hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The hooks a field holds, removed when dropped.
struct Hooks {
    mouse: HHOOK,
    keys: HHOOK,
}

impl Hooks {
    fn install() -> Result<Self> {
        // SAFETY: the hook procedures are this module's; the module handle
        // is this program's. Both hooks are removed when `Hooks` drops.
        let hooks = unsafe {
            let module = GetModuleHandleW(None)?;
            let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key_hook), Some(module.into()), 0)?;
            match SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook), Some(module.into()), 0) {
                Ok(mouse) => Self { mouse, keys },
                Err(e) => {
                    let _ = UnhookWindowsHookEx(keys);
                    return Err(e);
                }
            }
        };
        HOOKED.with(|h| h.set(h.get() + 1));
        Ok(hooks)
    }
}

impl Drop for Hooks {
    fn drop(&mut self) {
        // SAFETY: both were installed by this thread and are removed once.
        unsafe {
            let _ = UnhookWindowsHookEx(self.keys);
            let _ = UnhookWindowsHookEx(self.mouse);
        }
        HOOKED.with(|h| h.set(h.get().saturating_sub(1)));
    }
}

// ----------------------------------------------------------------- field

/// What a hotkey field says (the app's words).
#[derive(Clone, Copy, Debug)]
pub struct HotkeyWords<'a> {
    /// Its name for assistive technology: the action it starts.
    pub name: &'a str,
    /// Shown with no shortcut.
    pub placeholder: &'a str,
    /// Shown while it records, before a key.
    pub prompt: &'a str,
}

/// A field taking a shortcut (see the module). Cloning gives another handle
/// to the same one.
#[derive(Clone)]
pub struct HotkeyField(Rc<Inner>);

struct Inner {
    me: Weak<Inner>,
    /// The box.
    base: Base,
    /// The box over its note.
    column: NodeId,
    note: NoteLine,
    name: String,
    placeholder: String,
    prompt: String,
    names: Box<dyn Fn(Cap) -> String>,
    hotkey: Cell<Option<Hotkey>>,
    recording: RefCell<Option<Recording>>,
    /// The hooks, while it records and until the keys they took are up.
    hooks: RefCell<Option<Hooks>>,
    /// When recording ended, while the hooks wait for those keys.
    ended: Cell<Option<Instant>>,
    ticking: Cell<bool>,
    shown: RefCell<Option<Shown>>,
    on_change: Handler<Option<Hotkey>>,
}

struct Recording {
    recorder: Recorder,
    /// Its window, and whether that was in front when recording began:
    /// when it no longer is, the focus has left.
    window: Option<HWND>,
    front: bool,
    /// The window's client area's top left on the screen (pixels), and
    /// its scale, to tell a click on the box from one elsewhere.
    origin: (i32, i32),
    scale: f32,
}

struct Shown {
    plate: Plate,
    drawing: Drawing,
    ring: ShapeVisual,
    geometry: CompositionRoundedRectangleGeometry,
    shape: CompositionSpriteShape,
}

impl HotkeyField {
    /// A field named and worded by `words`, showing `hotkey`; `names` names
    /// each cap (the app's words: "Ctrl", "Num 1", "Mouse 4"…). It is
    /// [`FIELD_WIDTH`] wide unless the app gives its node another width.
    pub fn new(
        cx: &Rc<Context>,
        tree: &mut Tree,
        words: &HotkeyWords<'_>,
        names: impl Fn(Cap) -> String + 'static,
        hotkey: Option<Hotkey>,
    ) -> Result<Self> {
        let field = tree.add(
            Kind::Overlay,
            Props {
                min: Size::new(0.0, FIELD),
                max: Size::new(f32::INFINITY, FIELD),
                ..Props::default()
            },
        );
        let note = NoteLine::new(cx, tree);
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
        let base = Base::new(cx, field, radius::SM)?;
        base.without_shrink();
        Ok(Self(Rc::new_cyclic(|me| Inner {
            me: me.clone(),
            base,
            column,
            note,
            name: words.name.to_owned(),
            placeholder: words.placeholder.to_owned(),
            prompt: words.prompt.to_owned(),
            names: Box::new(names),
            hotkey: Cell::new(hotkey),
            recording: RefCell::default(),
            hooks: RefCell::default(),
            ended: Cell::new(None),
            ticking: Cell::new(false),
            shown: RefCell::default(),
            on_change: Handler::default(),
        })))
    }

    pub fn hotkey(&self) -> Option<Hotkey> {
        self.0.hotkey.get()
    }

    /// Shows `hotkey` (not reported); a recording ends without it.
    pub fn set_hotkey(&self, hotkey: Option<Hotkey>) -> Result<()> {
        let me = &self.0;
        if me.recording.borrow().is_some() {
            me.finish(Command::Cancel)?;
        }
        me.hotkey.set(hotkey);
        me.repaint()
    }

    /// `f` is called with the shortcut after each of the user's changes.
    pub fn on_change(&self, f: impl Fn(Option<Hotkey>) + 'static) {
        self.0.on_change.set(f);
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

    /// Off, it ends a recording as Esc does.
    pub fn set_enabled(&self, on: bool) -> Result<()> {
        let me = &self.0;
        if !on && me.recording.borrow().is_some() {
            me.finish(Command::Cancel)?;
        }
        if me.base.set_enabled(on)? {
            me.restyle()?;
            me.repaint()?;
        }
        Ok(())
    }

    pub fn recording(&self) -> bool {
        self.0.recording.borrow().is_some()
    }

    /// The box (the field without its note).
    pub fn field_node(&self) -> NodeId {
        self.0.base.node
    }

    /// Its note's line: under its box, in its node, unless the app puts it
    /// elsewhere before it is shown (a settings row's line under its
    /// control, [`SettingRow::under_control`](super::frame::SettingRow::under_control)).
    pub fn note_node(&self) -> NodeId {
        self.0.note.node
    }

    /// What it shows: its caps' names joined by "+", or the placeholder or
    /// the prompt.
    pub fn text(&self) -> String {
        self.0.text()
    }
}

impl Inner {
    fn cx(&self) -> &Rc<Context> {
        &self.base.cx
    }

    /// The caps it shows, none for the placeholder or the prompt.
    fn caps(&self) -> Vec<Cap> {
        if let Some(r) = self.recording.borrow().as_ref() {
            return match r.recorder.heard() {
                Heard::Nothing => Vec::new(),
                Heard::Held(caps) => caps,
                Heard::Caught(h) => h.caps(),
            };
        }
        self.hotkey.get().map(Hotkey::caps).unwrap_or_default()
    }

    fn text(&self) -> String {
        let caps = self.caps();
        if !caps.is_empty() {
            let names: Vec<String> = caps.into_iter().map(|c| (self.names)(c)).collect();
            return names.join("+");
        }
        if self.recording.borrow().is_some() {
            self.prompt.clone()
        } else {
            self.placeholder.clone()
        }
    }

    /// Its look: an input's plate, edged by the note's colour.
    fn look(&self) -> Look {
        let cx = self.cx();
        let mut look = input(cx, radius::SM, self.base.enabled());
        if let Some(n) = self.note.get() {
            if n.level != super::field::Level::Info && self.base.enabled() {
                look.line = Some(n.level.colour(cx));
            }
        }
        look
    }

    fn restyle(&self) -> Result<()> {
        if let Some(s) = self.shown.borrow().as_ref() {
            s.plate.set_look(self.cx(), self.look())?;
            s.plate.hover(self.base.hovered(), true)?;
        }
        Ok(())
    }

    fn repaint(&self) -> Result<()> {
        if let Some(s) = self.shown.borrow().as_ref() {
            s.drawing.repaint()?;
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
        let enabled = me.base.enabled();
        let caps = me.caps();
        if caps.is_empty() {
            let (text, colour) = if me.recording.borrow().is_some() {
                (me.prompt.clone(), cx.colour(TEXT_SECONDARY))
            } else {
                (me.placeholder.clone(), muted(cx))
            };
            let colour = if enabled { colour } else { muted(cx) };
            let room = (w - 2.0 * FIELD_PAD).max(1.0);
            return line(
                cx,
                dc,
                &text,
                Style::BODY,
                colour,
                FIELD_PAD,
                h / 2.0,
                room,
                w,
            );
        }
        // The caps, left to right from the start edge.
        let names: Vec<String> = caps.into_iter().map(|c| (me.names)(c)).collect();
        let widths: Vec<f32> = names
            .iter()
            .map(|n| {
                (cx.measure(n, Style::MICRO) + 2.0 * KEY_CAP_PAD)
                    .max(KEY_CAP)
                    .ceil()
            })
            .collect();
        let gap = space::SCALE[1];
        let total = widths.iter().sum::<f32>() + gap * (widths.len() - 1) as f32;
        let mut x = cx.x(FIELD_PAD, total, w);
        let y = cx.snap((h - KEY_CAP) / 2.0);
        let fill = if enabled {
            cx.colour(TEXT_SECONDARY)
        } else {
            muted(cx)
        };
        let ink = cx.colour(BG_BASE);
        for (name, cap) in names.iter().zip(widths) {
            let left = cx.snap(x);
            plate(dc, rect(left, y, cap, KEY_CAP), [radius::XS; 4], fill, None)?;
            centred(
                cx,
                dc,
                name,
                Style::MICRO,
                ink,
                (left + cap / 2.0, y + KEY_CAP / 2.0),
            )?;
            x += cap + gap;
        }
        Ok(())
    }

    /// The ring round the box: the focus ring's place and width.
    fn place_ring(&self, s: &Shown) -> Result<()> {
        let (w, h) = self.base.size();
        let px = 1.0 / self.cx().scale;
        let reach = (focus::GAP_PX + focus::RING_PX) * px;
        // The stroke is centred on the geometry's edge.
        let middle = (focus::GAP_PX + focus::RING_PX / 2.0) * px;
        s.ring.SetOffset(v3(-reach, -reach))?;
        s.ring.SetSize(v2(w + 2.0 * reach, h + 2.0 * reach))?;
        s.geometry.SetOffset(v2(reach - middle, reach - middle))?;
        s.geometry.SetSize(v2(w + 2.0 * middle, h + 2.0 * middle))?;
        let corner = radius::SM + middle;
        s.geometry.SetCornerRadius(v2(corner, corner))?;
        s.shape.SetStrokeThickness(focus::RING_PX * px)
    }

    /// The ring shows while it records, breathing (steady with reduced
    /// motion).
    fn ring(&self, on: bool) -> Result<()> {
        let shown = self.shown.borrow();
        let Some(s) = shown.as_ref() else {
            return Ok(());
        };
        let opacity = HSTRING::from("Opacity");
        s.ring.StopAnimation(&opacity)?;
        s.ring.SetOpacity(1.0)?;
        s.ring.SetIsVisible(on)?;
        if on && !self.cx().motion().reduced() {
            let c = self.cx().ui.compositor();
            let a = c.CreateScalarKeyFrameAnimation()?;
            a.InsertKeyFrame(0.0, 1.0)?;
            a.InsertKeyFrame(0.5, WAIT_DIM)?;
            a.InsertKeyFrame(1.0, 1.0)?;
            a.SetDuration(Duration::from_secs_f32(WAIT_PULSE).into())?;
            a.SetIterationBehavior(AnimationIterationBehavior::Forever)?;
            crate::motion::start_endless(&s.ring.cast()?, "Opacity", &a.cast()?)?;
        }
        Ok(())
    }

    /// Starts recording, in `window`.
    fn start(&self, window: &Window) -> Result<()> {
        if self.recording.borrow().is_some() || RECORDING.with(Cell::get) || !self.base.enabled() {
            return Ok(());
        }
        // Asked for from behind another window (by voice): it comes in front,
        // or nothing is recorded. The hooks take every key of the PC until a
        // window that was in front is left.
        if let Some(h) = window.hwnd().filter(|_| hooks_allowed()) {
            // SAFETY: plain calls about this thread's own window.
            let front = unsafe {
                GetForegroundWindow() == h
                    || SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h
            };
            if !front {
                return Ok(());
            }
        }
        // The hooks of a recording that ended may still wait for its keys.
        if self.hooks.borrow().is_none() && hooks_allowed() {
            *self.hooks.borrow_mut() = Hooks::install().ok();
        }
        HEARD.with(|h| h.borrow_mut().clear());
        CLICK.with(|c| c.set(None));
        RECORDING.with(|r| r.set(true));
        self.ended.set(None);
        let hwnd = window.hwnd();
        // SAFETY: reads which window is in front, and where this one's
        // client area is on the screen.
        let (front, origin) = unsafe {
            let front = hwnd.is_some_and(|h| GetForegroundWindow() == h);
            let mut p = POINT::default();
            if let Some(h) = hwnd {
                let _ = ClientToScreen(h, &mut p);
            }
            (front, (p.x, p.y))
        };
        *self.recording.borrow_mut() = Some(Recording {
            recorder: Recorder::default(),
            window: hwnd,
            front,
            origin,
            scale: window.scale(),
        });
        self.ring(true)?;
        self.repaint()?;
        // The window's focus ring gives way to the recording's.
        self.cx().remap();
        self.tick()
    }

    /// Ends recording: `command` says with which shortcut.
    fn finish(&self, command: Command) -> Result<()> {
        let Some(r) = self.recording.borrow_mut().take() else {
            return Ok(());
        };
        RECORDING.with(|r| r.set(false));
        self.ended.set(Some(Instant::now()));
        let before = self.hotkey.get();
        let after = match command {
            Command::Keep => r.recorder.caught.or(before),
            Command::Cancel => before,
            Command::Clear => None,
        };
        self.hotkey.set(after);
        self.ring(false)?;
        self.repaint()?;
        self.cx().remap();
        if after != before {
            self.on_change.call(after);
        }
        Ok(())
    }

    /// Whether `p` (screen pixels) is on the box.
    fn on_box(&self, r: &Recording, p: (i32, i32)) -> bool {
        let f = self.base.frame();
        let x = (p.0 - r.origin.0) as f32 / r.scale;
        let y = (p.1 - r.origin.1) as f32 / r.scale;
        x >= f.x && x < f.x + f.w && y >= f.y && y < f.y + f.h
    }

    /// Reads what the hooks heard, once a frame while it records and until
    /// the hooks are gone.
    fn tick(&self) -> Result<()> {
        let heard = HEARD.with(|h| std::mem::take(&mut *h.borrow_mut()));
        let click = CLICK.with(Cell::take);
        let mut command = None;
        let mut changed = false;
        if let Some(r) = self.recording.borrow_mut().as_mut() {
            let before = r.recorder.clone();
            for (vk, down) in heard {
                if down {
                    command = r.recorder.down(vk);
                    if command.is_some() {
                        break;
                    }
                } else {
                    r.recorder.up(vk);
                }
            }
            changed = r.recorder.heard() != before.heard();
            if command.is_none() {
                let away = click.is_some_and(|p| !self.on_box(r, p));
                // SAFETY: reads which window is in front.
                let behind = r.front
                    && r.window
                        .is_some_and(|h| unsafe { GetForegroundWindow() } != h);
                if away || behind {
                    command = Some(Command::Keep);
                }
            }
        }
        if changed {
            self.repaint()?;
        }
        if let Some(c) = command {
            self.finish(c)?;
        }
        if self.recording.borrow().is_none() {
            let released = HELD.with(|h| h.borrow().is_empty());
            let waited = self
                .ended
                .get()
                .is_some_and(|t| t.elapsed() >= Duration::from_secs_f32(HOOK_RELEASE));
            if released || waited || self.hooks.borrow().is_none() {
                if waited && !RECORDING.with(Cell::get) {
                    HELD.with(|h| h.borrow_mut().clear());
                }
                self.hooks.borrow_mut().take();
                self.ticking.set(false);
                return Ok(());
            }
        }
        self.ticking.set(true);
        let weak = Weak::clone(&self.me);
        self.cx()
            .ui
            .after(Duration::from_secs_f32(HOOK_TICK), move || {
                if let Some(me) = weak.upgrade() {
                    tell(me.tick());
                }
            })
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        if self.recording.get_mut().take().is_some() {
            RECORDING.with(|r| r.set(false));
        }
    }
}

impl Widget for HotkeyField {
    fn node(&self) -> NodeId {
        self.0.column
    }

    fn show(&self, tree: &Tree, scene: &mut Scene) -> Result<()> {
        let me = &self.0;
        let cx = Rc::clone(me.cx());
        let r = me.base.show(tree, scene)?;
        let plate = Plate::new(&cx, &me.base.root, me.look())?;
        let weak = Weak::clone(&me.me);
        let drawing = Drawing::new(
            &cx,
            &me.base.root,
            (r.w, r.h),
            Box::new(move |dc, size| Inner::paint(&weak, dc, size)),
        )?;
        let c = cx.ui.compositor();
        let ring = c.CreateShapeVisual()?;
        let geometry = c.CreateRoundedRectangleGeometry()?;
        let shape = c.CreateSpriteShapeWithGeometry(&geometry)?;
        shape.SetStrokeBrush(&c.CreateColorBrushWithColor(ui_color(cx.accent))?)?;
        ring.Shapes()?.Append(&shape)?;
        ring.SetIsVisible(false)?;
        me.base.root.Children()?.InsertAtTop(&ring)?;
        me.note.show(&cx, tree, scene)?;
        let shown = Shown {
            plate,
            drawing,
            ring,
            geometry,
            shape,
        };
        me.place_ring(&shown)?;
        *me.shown.borrow_mut() = Some(shown);
        if me.recording.borrow().is_some() {
            me.ring(true)?;
        }
        self.place(tree)
    }

    fn place(&self, tree: &Tree) -> Result<()> {
        let me = &self.0;
        let r = me.base.place(tree)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.drawing.resize(me.cx(), (r.w, r.h))?;
            me.place_ring(s)?;
        }
        me.note.place(me.cx(), tree)?;
        me.repaint()
    }

    fn interactive(&self, map: &mut HashMap<NodeId, Interactive>) {
        let me = &self.0;
        let mut i = me.base.interactive();
        // Its own ring shows while it records.
        i.ring = me.recording.borrow().is_none();
        map.insert(me.base.node, i);
    }

    fn input(&self, window: &Window, event: &Event) -> Result<bool> {
        let me = &self.0;
        let hovered = |on: bool| match me.shown.borrow().as_ref() {
            Some(s) => s.plate.hover(on, true),
            None => Ok(()),
        };
        if me.base.pointer(event, hovered)? {
            return Ok(true);
        }
        let node = me.base.node;
        match *event {
            Event::Invoke(n, by) if n == node => {
                if me.recording.borrow().is_none() {
                    me.start(window)?;
                } else if by == By::Keyboard {
                    // Enter, heard by the window (without the hooks).
                    me.finish(Command::Keep)?;
                }
                Ok(true)
            }
            Event::Key(Some(n), chord) if n == node && me.recording.borrow().is_some() => {
                let command = me
                    .recording
                    .borrow_mut()
                    .as_mut()
                    .and_then(|r| r.recorder.chord(chord));
                match command {
                    Some(c) => me.finish(c)?,
                    None => me.repaint()?,
                }
                Ok(true)
            }
            Event::Focus(n, false) if n == node => {
                me.finish(Command::Keep)?;
                Ok(false)
            }
            _ => Ok(false),
        }
    }

    fn access(&self, out: &mut Vec<Access>) {
        let me = &self.0;
        let mut a = Access::new(me.base.node, Role::Button, me.name.clone());
        a.value = Some(me.text());
        a.description = match me.note.get() {
            Some(n) => n.text,
            None if me.recording.borrow().is_some() => me.prompt.clone(),
            None => String::new(),
        };
        a.enabled = me.base.enabled();
        out.push(a);
    }

    fn pin(&self, pin: Option<Pin>) -> Result<()> {
        let me = &self.0;
        me.base.set_pin(pin)?;
        if let Some(s) = me.shown.borrow().as_ref() {
            s.plate.hover(me.base.hovered(), false)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Mods;

    const LCTRL: u16 = 0xA2;
    const RCTRL: u16 = 0xA3;
    const LSHIFT: u16 = 0xA0;
    const LALT: u16 = 0xA4;
    const LWIN: u16 = 0x5B;
    const S: u16 = 0x53;
    const F13: u16 = 0x7C;

    /// Presses and lets go of `keys` in turn: each goes down, then all come
    /// up in the other order.
    fn press(r: &mut Recorder, keys: &[u16]) -> Option<Command> {
        for &k in keys {
            if let Some(c) = r.down(k) {
                return Some(c);
            }
        }
        for &k in keys.iter().rev() {
            r.up(k);
        }
        None
    }

    #[test]
    fn a_chord_is_its_modifiers_and_its_key() {
        let mut r = Recorder::default();
        assert_eq!(r.down(LCTRL), None);
        assert_eq!(r.heard(), Heard::Held(vec![Cap::Ctrl]));
        r.down(LSHIFT);
        assert_eq!(r.heard(), Heard::Held(vec![Cap::Ctrl, Cap::Shift]));
        r.down(S);
        let ctrl_shift_s = Hotkey::new(S).ctrl().shift();
        assert_eq!(r.heard(), Heard::Caught(ctrl_shift_s));
        // Letting go shows it still, whatever the order.
        r.up(LCTRL);
        r.up(S);
        r.up(LSHIFT);
        assert_eq!(r.caught, Some(ctrl_shift_s));
        assert_eq!(r.heard(), Heard::Caught(ctrl_shift_s));
        assert_eq!(
            ctrl_shift_s.caps(),
            vec![Cap::Ctrl, Cap::Shift, Cap::Key(S)]
        );
        // Windows' order, whatever the order they were pressed in.
        press(&mut r, &[LSHIFT, LALT, LWIN, LCTRL, F13]);
        let all = Hotkey::new(F13).win().ctrl().alt().shift();
        assert_eq!(r.caught, Some(all));
        assert_eq!(
            all.caps(),
            vec![Cap::Win, Cap::Ctrl, Cap::Alt, Cap::Shift, Cap::Key(F13)]
        );
    }

    #[test]
    fn a_modifier_alone_is_a_key_with_its_side() {
        let mut r = Recorder::default();
        press(&mut r, &[RCTRL]);
        assert_eq!(r.caught, Some(Hotkey::new(RCTRL)));
        // Two: the last pressed is the key.
        press(&mut r, &[LCTRL, LALT]);
        assert_eq!(r.caught, Some(Hotkey::new(LALT).ctrl()));
        // The Win key alone.
        press(&mut r, &[LWIN]);
        assert_eq!(r.caught, Some(Hotkey::new(LWIN)));
        // A modifier let go after a chord adds nothing.
        press(&mut r, &[LCTRL, S]);
        assert_eq!(r.caught, Some(Hotkey::new(S).ctrl()));
        // A key held repeats: the same shortcut.
        r.down(LSHIFT);
        r.down(S);
        r.down(S);
        r.up(S);
        r.up(LSHIFT);
        assert_eq!(r.caught, Some(Hotkey::new(S).shift()));
    }

    #[test]
    fn enter_esc_and_backspace_are_commands_only_alone() {
        let mut r = Recorder::default();
        assert_eq!(r.down(ENTER), Some(Command::Keep));
        assert_eq!(r.down(ESCAPE), Some(Command::Cancel));
        assert_eq!(r.down(BACKSPACE), Some(Command::Clear));
        assert_eq!(r.caught, None);
        assert_eq!(press(&mut r, &[LCTRL, ENTER]), None);
        assert_eq!(r.caught, Some(Hotkey::new(ENTER).ctrl()));
        assert_eq!(press(&mut r, &[LSHIFT, ESCAPE]), None);
        assert_eq!(r.caught, Some(Hotkey::new(ESCAPE).shift()));
        // The mouse's buttons are keys like any other.
        press(&mut r, &[LALT, MOUSE_5]);
        assert_eq!(r.caught, Some(Hotkey::new(MOUSE_5).alt()));
        // The window's chords (without the hooks) say the same.
        let mut w = Recorder::default();
        assert_eq!(
            w.chord(Chord::new(Mods::NONE, Key::ENTER)),
            Some(Command::Keep)
        );
        assert_eq!(
            w.chord(Chord::new(Mods::NONE, Key::ESCAPE)),
            Some(Command::Cancel)
        );
        assert_eq!(
            w.chord(Chord::new(Mods::NONE, Key::BACKSPACE)),
            Some(Command::Clear)
        );
        assert_eq!(w.chord(Chord::new(Mods::CTRL, Key::of('k'))), None);
        assert_eq!(w.caught, Some(Hotkey::new(0x4B).ctrl()));
    }

    #[test]
    fn the_hooks_take_keys_only_while_recording_and_their_releases_after() {
        RECORDING.with(|r| r.set(false));
        HELD.with(|h| h.borrow_mut().clear());
        HEARD.with(|h| h.borrow_mut().clear());
        // Not recording: everything goes on.
        assert!(!take(S, true));
        assert!(!take(S, false));
        // Recording: every key is taken, and heard.
        RECORDING.with(|r| r.set(true));
        assert!(take(LCTRL, true));
        assert!(take(S, true));
        // A program's typed character is not a key.
        assert!(!take(PACKET, true));
        // A key that went down before recording comes up as it went down:
        // to its program (the field still hears it).
        assert!(!take(LALT, false));
        assert!(take(S, false));
        // Recording ends with Ctrl held: its release is still taken, once.
        RECORDING.with(|r| r.set(false));
        assert!(take(LCTRL, false));
        assert!(!take(LCTRL, false));
        assert!(!take(S, true));
        let heard = HEARD.with(|h| std::mem::take(&mut *h.borrow_mut()));
        assert_eq!(
            heard,
            vec![(LCTRL, true), (S, true), (LALT, false), (S, false)]
        );
        assert!(HELD.with(|h| h.borrow().is_empty()));
    }

    #[test]
    fn the_keyboard_hook_takes_a_key_while_recording() {
        RECORDING.with(|r| r.set(true));
        HELD.with(|h| h.borrow_mut().clear());
        HEARD.with(|h| h.borrow_mut().clear());
        let info = KBDLLHOOKSTRUCT {
            vkCode: u32::from(F13),
            ..KBDLLHOOKSTRUCT::default()
        };
        let lparam = LPARAM(&info as *const KBDLLHOOKSTRUCT as isize);
        // SAFETY: lparam points at a KBDLLHOOKSTRUCT for the call's length.
        let taken = unsafe { key_hook(HC_ACTION as i32, WPARAM(0x100), lparam) };
        assert_eq!(taken, LRESULT(1));
        let up = KBDLLHOOKSTRUCT {
            flags: LLKHF_UP,
            ..info
        };
        let lparam = LPARAM(&up as *const KBDLLHOOKSTRUCT as isize);
        // SAFETY: as above.
        let taken = unsafe { key_hook(HC_ACTION as i32, WPARAM(0x101), lparam) };
        assert_eq!(taken, LRESULT(1));
        RECORDING.with(|r| r.set(false));
        let heard = HEARD.with(|h| std::mem::take(&mut *h.borrow_mut()));
        assert_eq!(heard, vec![(F13, true), (F13, false)]);
    }
}
