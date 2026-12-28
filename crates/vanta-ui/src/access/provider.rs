//! UI Automation's providers for a window (see [`super`]): the window's
//! fragment root and one provider for each element, answered on the UI
//! thread from the window's snapshot.
//!
//! The providers are not agile and ask for COM's threading, so UI
//! Automation calls them on the UI thread (a single-threaded apartment)
//! between messages. A request that acts does what the keyboard would, as
//! the window's input: an invoke is sent as [`Event::Invoke`] from a posted
//! message (`IInvokeProvider::Invoke` must return at once); a toggle, a
//! selection, an expansion, a value, a scroll and the focus at once, so
//! that what is read next is the new state, unless the window is handing
//! the app an event already: then from a posted message too.
//!
//! `#![allow(unsafe_code)]`: COM objects and UI Automation's functions.
//! `#![allow(non_upper_case_globals)]`: UI Automation's ids keep
//! Windows' names where they are matched.
#![allow(unsafe_code)]
#![allow(non_upper_case_globals)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicUsize, Ordering};

use windows::core::{
    implement, Error, IUnknown, IUnknownImpl, Interface, Ref, Result, BOOL, BSTR, HRESULT, PCWSTR,
};
use windows::Win32::Foundation::{E_INVALIDARG, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VT_I4, VT_R8, VT_UNKNOWN};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows::Win32::UI::WindowsAndMessaging::{IsIconic, WM_APP};

use super::text::range as text_range;
use super::{
    changes, live, Change, Control, Element, Live, Pattern, Property, Snapshot, Source, TextView,
};
use crate::input::{By, Event, Value, WHEEL_LINE};
use crate::layout::{NodeId, Rect, ScrollAxis, ScrollState};
use crate::widgets::{Checked, Range, Role};
use crate::window::WindowInner;

/// The window's private messages: tell clients what changed; hand the app
/// the actions asked for.
pub(crate) const WM_ACCESS_CHANGED: u32 = WM_APP + 0x31;
pub(crate) const WM_ACCESS_ACT: u32 = WM_APP + 0x32;

pub(crate) fn gone() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

fn not_enabled() -> Error {
    Error::from_hresult(HRESULT(UIA_E_ELEMENTNOTENABLED as i32))
}

fn invalid() -> Error {
    Error::from_hresult(HRESULT(UIA_E_INVALIDOPERATION as i32))
}

/// "None": an empty out pointer with S_OK.
fn none<T>() -> Result<T> {
    Err(Error::empty())
}

thread_local! {
    /// See [`meanwhile`].
    static MEANWHILE: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// `f` runs whenever UI Automation is told that a window of this thread goes
/// (tests). With a client listening that is a call to another program, and
/// Windows tells this thread of other apps' windows before it ends.
pub fn meanwhile(f: Option<Rc<dyn Fn()>>) {
    MEANWHILE.with(|m| *m.borrow_mut() = f);
}

fn listening() -> bool {
    // SAFETY: a plain query.
    unsafe { UiaClientsAreListening().as_bool() }
}

/// A window's side of UI Automation: what it was given, what it read last
/// and the providers it handed out.
pub(crate) struct Hub {
    window: Weak<WindowInner>,
    hwnd: HWND,
    source: Source,
    /// What clients read; read again once stale.
    now: RefCell<Option<Rc<Snapshot>>>,
    stale: Cell<bool>,
    /// What clients were last told of, and the node with the focus then.
    told: RefCell<Option<(Rc<Snapshot>, Option<NodeId>)>>,
    /// A message to tell them what changed is on its way.
    posted: Cell<bool>,
    /// Actions waiting for the message loop.
    queue: RefCell<Vec<Event>>,
    root: RefCell<Option<IRawElementProviderSimple>>,
    /// The roots of the parts shown apart, each in a popup window of its
    /// own (as Windows' menus are), with that window.
    part_roots: RefCell<HashMap<NodeId, (HWND, IRawElementProviderSimple)>>,
    /// The element providers handed out, by tree and node: one for each
    /// element while it lasts.
    items: RefCell<HashMap<(u32, NodeId), IRawElementProviderSimple>>,
}

impl Hub {
    pub(crate) fn new(window: Weak<WindowInner>, hwnd: HWND, source: Source) -> Rc<Self> {
        Rc::new(Self {
            window,
            hwnd,
            source,
            now: RefCell::new(None),
            stale: Cell::new(true),
            told: RefCell::new(None),
            posted: Cell::new(false),
            queue: RefCell::new(Vec::new()),
            root: RefCell::new(None),
            part_roots: RefCell::default(),
            items: RefCell::new(HashMap::new()),
        })
    }

    fn window(&self) -> Result<Rc<WindowInner>> {
        self.window.upgrade().ok_or_else(gone)
    }

    /// The elements as they are now (read again when stale; what was read
    /// last while the app is busy).
    pub(crate) fn snapshot(&self) -> Rc<Snapshot> {
        if self.stale.get() || self.now.borrow().is_none() {
            if let Some(s) = (self.source)() {
                *self.now.borrow_mut() = Some(Rc::new(s));
                self.stale.set(false);
            }
        }
        let now = self.now.borrow().clone();
        now.unwrap_or_default()
    }

    /// Something may have changed: read again when asked, with nothing
    /// told.
    pub(crate) fn stale(&self) {
        self.stale.set(true);
    }

    /// Something may have changed: read again when asked, and tell clients
    /// from the message loop.
    pub(crate) fn changed(&self) {
        self.stale.set(true);
        if !self.posted.get() && listening() {
            if let Ok(w) = self.window() {
                if w.post(WM_ACCESS_CHANGED) {
                    self.posted.set(true);
                }
            }
        }
    }

    /// The window's root provider, made on first use.
    pub(crate) fn root(self: &Rc<Self>) -> IRawElementProviderSimple {
        if let Some(r) = self.root.borrow().as_ref() {
            return r.clone();
        }
        let r: IRawElementProviderSimple = Root {
            hub: Rc::downgrade(self),
            hwnd: self.hwnd,
            part: None,
        }
        .into();
        *self.root.borrow_mut() = Some(r.clone());
        r
    }

    /// The root of `part`'s popup window (the window's own when none, or
    /// when that popup shows no more).
    fn root_of(self: &Rc<Self>, part: Option<NodeId>) -> IRawElementProviderSimple {
        let Some(part) = part else {
            return self.root();
        };
        if let Some((_, r)) = self.part_roots.borrow().get(&part) {
            return r.clone();
        }
        let hwnd = self
            .window
            .upgrade()
            .and_then(|w| w.popup_of(part))
            .and_then(|p| p.input_hwnd());
        match hwnd {
            Some(hwnd) => self.part_root(part, hwnd),
            None => self.root(),
        }
    }

    fn part_root(self: &Rc<Self>, part: NodeId, hwnd: HWND) -> IRawElementProviderSimple {
        if let Some((_, r)) = self.part_roots.borrow().get(&part) {
            return r.clone();
        }
        let r: IRawElementProviderSimple = Root {
            hub: Rc::downgrade(self),
            hwnd,
            part: Some(part),
        }
        .into();
        self.part_roots.borrow_mut().insert(part, (hwnd, r.clone()));
        r
    }

    /// Answers `WM_GETOBJECT` for the popup window `hwnd` that shows
    /// `part`.
    pub(crate) fn answer_part(
        self: &Rc<Self>,
        part: NodeId,
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        if lparam.0 as u32 as i32 != UiaRootObjectId {
            return None;
        }
        let root = self.part_root(part, hwnd);
        // SAFETY: the popup window's own message, its parameters unchanged.
        Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) })
    }

    /// The popup window `hwnd` that showed `part` is going.
    pub(crate) fn part_closed(&self, part: NodeId, hwnd: HWND) {
        // The same part may show in another window by now.
        let is_its = |roots: &HashMap<NodeId, (HWND, IRawElementProviderSimple)>| {
            roots.get(&part).is_some_and(|(shown, _)| *shown == hwnd)
        };
        let gone = is_its(&self.part_roots.borrow());
        if gone {
            self.part_roots.borrow_mut().remove(&part);
            // SAFETY: the call UI Automation asks for when a window goes.
            unsafe {
                UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
            }
        }
    }

    /// UI Automation lets go of the providers of the elements `which` says,
    /// by their tree and node.
    fn let_go(&self, which: impl Fn(u32, NodeId) -> bool) {
        let went: Vec<IRawElementProviderSimple> = {
            let mut items = self.items.borrow_mut();
            let went = items.extract_if(|&(tree, node), _| which(tree, node));
            went.map(|(_, p)| p).collect()
        };
        for p in &went {
            // SAFETY: a provider made here, in none of its own calls.
            let _ = unsafe { UiaDisconnectProvider(p) };
        }
    }

    /// The provider of `node`'s element in tree `tree`.
    pub(crate) fn item(self: &Rc<Self>, tree: u32, node: NodeId) -> IRawElementProviderSimple {
        if let Some(p) = self.items.borrow().get(&(tree, node)) {
            return p.clone();
        }
        let part = self.now.borrow().as_ref().and_then(|s| {
            let i = s.find(node).filter(|_| s.tree == tree)?;
            s.get(i).part
        });
        let p: IRawElementProviderSimple = Item {
            hub: Rc::downgrade(self),
            tree,
            node,
            root: self.root_of(part),
            _counted: Counted::new(),
        }
        .into();
        self.items.borrow_mut().insert((tree, node), p.clone());
        p
    }

    fn fragment(self: &Rc<Self>, s: &Snapshot, i: usize) -> Result<IRawElementProviderFragment> {
        self.item(s.tree, s.get(i).access.node).cast()
    }

    /// Answers `WM_GETOBJECT` for UI Automation.
    pub(crate) fn answer(self: &Rc<Self>, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
        // The object id is a DWORD: compared as one.
        if lparam.0 as u32 as i32 != UiaRootObjectId {
            return None;
        }
        let root = self.root();
        // SAFETY: the window's own message, its parameters unchanged.
        Some(unsafe { UiaReturnRawElementProvider(self.hwnd, wparam, lparam, &root) })
    }

    /// The window is going (`WM_DESTROY`): UI Automation lets go of its
    /// providers, which answer that their element is gone from now on.
    pub(crate) fn closed(&self) {
        let told = MEANWHILE
            .try_with(|m| m.borrow().clone())
            .unwrap_or_default();
        if let Some(f) = told {
            f();
        }
        // The calls for the windows let go of those alone: what UI
        // Automation keeps for a client of each element stays until it is
        // told of that one. It is named by its root: the roots go last.
        self.let_go(|_, _| true);
        let part_roots: Vec<_> = self.part_roots.borrow_mut().drain().collect();
        let part_roots = part_roots.into_iter().map(|(_, (hwnd, r))| (hwnd, r));
        let root = self.root.borrow_mut().take().map(|r| (self.hwnd, r));
        for (hwnd, r) in part_roots.chain(root) {
            // SAFETY: as above; the call UI Automation asks for in
            // WM_DESTROY, for the window and those of its popups.
            unsafe {
                let _ = UiaDisconnectProvider(&r);
                UiaReturnRawElementProvider(hwnd, WPARAM(0), LPARAM(0), None);
            }
        }
        self.items.borrow_mut().clear();
        self.queue.borrow_mut().clear();
    }

    /// The element with the focus, when the window has Windows' focus.
    fn focused(&self, s: &Snapshot) -> Option<usize> {
        let w = self.window.upgrade()?;
        // SAFETY: a plain query.
        if unsafe { GetFocus() } != self.hwnd {
            return None;
        }
        w.focused_node().and_then(|n| s.owner(n))
    }

    /// The nodes of element `i` that take the focus.
    fn focusable(&self, s: &Snapshot, i: usize) -> Vec<NodeId> {
        let Some(w) = self.window.upgrade() else {
            return Vec::new();
        };
        let mut nodes = w.focusable_nodes();
        nodes.retain(|&n| s.owner(n) == Some(i));
        nodes
    }

    /// Tells clients what changed since they were last told.
    pub(crate) fn report(self: &Rc<Self>) {
        self.posted.set(false);
        if !listening() {
            return;
        }
        let new = self.snapshot();
        let focus = self.focused(&new);
        let node = focus.map(|i| new.get(i).access.node);
        let told = self.told.borrow_mut().replace((Rc::clone(&new), node));
        let list = match told {
            Some((old, was)) => {
                let was = was.and_then(|n| old.find(n));
                changes(&old, &new, (was, focus))
            }
            None => focus.map(Change::Focus).into_iter().collect(),
        };
        for change in &list {
            self.raise(&new, change);
        }
        // Elements that went: UI Automation lets go of their providers.
        self.let_go(|tree, node| tree != new.tree || new.find(node).is_none());
    }

    fn raise(self: &Rc<Self>, s: &Snapshot, change: &Change) {
        let item = |i: usize| self.item(s.tree, s.get(i).access.node);
        let event = |p: &IRawElementProviderSimple, id: UIA_EVENT_ID| {
            // SAFETY: a provider of this window.
            let _ = unsafe { UiaRaiseAutomationEvent(p, id) };
        };
        match change {
            Change::Structure => {
                let mut roots = vec![self.root()];
                roots.extend(self.part_roots.borrow().values().map(|(_, r)| r.clone()));
                for root in roots {
                    // SAFETY: the root's children are to be read again; the
                    // root of a window has no runtime id of its own.
                    let _ = unsafe {
                        UiaRaiseStructureChangedEvent(
                            &root,
                            StructureChangeType_ChildrenInvalidated,
                            std::ptr::null_mut(),
                            0,
                        )
                    };
                }
            }
            Change::Property(i, p) => {
                let (id, old, new) = property(p);
                // SAFETY: a provider of this window; the values live
                // through the call.
                let _ =
                    unsafe { UiaRaiseAutomationPropertyChangedEvent(&item(*i), id, &old, &new) };
            }
            Change::Selected(i) => event(&item(*i), UIA_SelectionItem_ElementSelectedEventId),
            Change::MenuOpened(i) => event(&item(*i), UIA_MenuOpenedEventId),
            Change::MenuClosed(n) => event(&self.item(s.tree, *n), UIA_MenuClosedEventId),
            Change::ToolTipOpened(i) => event(&item(*i), UIA_ToolTipOpenedEventId),
            Change::ToolTipClosed(n) => event(&self.item(s.tree, *n), UIA_ToolTipClosedEventId),
            Change::Live(i) => event(&item(*i), UIA_LiveRegionChangedEventId),
            Change::Alert(i) => event(&item(*i), UIA_SystemAlertEventId),
            Change::TextChanged(i) => event(&item(*i), UIA_Text_TextChangedEventId),
            Change::TextSelection(i) => event(&item(*i), UIA_Text_TextSelectionChangedEventId),
            Change::Focus(i) => event(&item(*i), UIA_AutomationFocusChangedEventId),
        }
    }

    /// Hands the app an action: now, or from the message loop when `later`
    /// or while it is being handed an event already.
    fn act(&self, event: Event, later: bool) -> Result<()> {
        let w = self.window()?;
        if later || w.delivering() {
            self.queue.borrow_mut().push(event);
            if !w.post(WM_ACCESS_ACT) {
                self.queue.borrow_mut().pop();
                return Err(Error::from_thread());
            }
        } else {
            w.deliver(vec![event]);
        }
        Ok(())
    }

    /// Hands the app the actions that waited.
    pub(crate) fn acts(&self) {
        let events = std::mem::take(&mut *self.queue.borrow_mut());
        if let Ok(w) = self.window() {
            for e in events {
                w.deliver(vec![e]);
            }
        }
    }

    /// A frame in the window (DIPs) on the screen (pixels), where `part`
    /// (shown apart, in a popup window of its own; none: the window
    /// itself) shows it.
    pub(crate) fn screen_rect(&self, part: Option<NodeId>, r: Rect) -> UiaRect {
        let Some(w) = self.window.upgrade() else {
            return UiaRect::default();
        };
        if let Some(popup) = part.and_then(|p| w.popup_of(p)) {
            return match popup.to_screen(r) {
                Some((left, top, width, height)) => UiaRect {
                    left,
                    top,
                    width,
                    height,
                },
                None => UiaRect::default(),
            };
        }
        let scale = f64::from(w.scale_now());
        let mut origin = POINT::default();
        // SAFETY: a point of the window's own client area.
        let _ = unsafe { ClientToScreen(self.hwnd, &mut origin) };
        // Whole pixels, as the layout snapped the frame to them: UI
        // Automation cuts each of the four numbers to a whole one, and a
        // float's error (192.99999 for 193) would cost a pixel.
        let x = |dips: f32| (f64::from(origin.x) + f64::from(dips) * scale).round();
        let y = |dips: f32| (f64::from(origin.y) + f64::from(dips) * scale).round();
        let (left, top) = (x(r.x), y(r.y));
        UiaRect {
            left,
            top,
            width: x(r.x + r.w) - left,
            height: y(r.y + r.h) - top,
        }
    }

    /// A point on the screen (pixels) in the window (DIPs), as `part`
    /// shows it (see [`Hub::screen_rect`]).
    pub(crate) fn window_point(&self, part: Option<NodeId>, x: f64, y: f64) -> (f32, f32) {
        let Some(w) = self.window.upgrade() else {
            return (f32::NAN, f32::NAN);
        };
        let mut p = POINT {
            x: x.round() as i32,
            y: y.round() as i32,
        };
        if let Some(popup) = part.and_then(|n| w.popup_of(n)) {
            return popup.to_window(p).unwrap_or((f32::NAN, f32::NAN));
        }
        let scale = w.scale_now();
        // SAFETY: converts into the window's own client area.
        let _ = unsafe { ScreenToClient(self.hwnd, &mut p) };
        (p.x as f32 / scale, p.y as f32 / scale)
    }

    fn minimized(&self) -> bool {
        // SAFETY: a plain query of the window.
        unsafe { IsIconic(self.hwnd).as_bool() }
    }

    /// Scrolls the scroll node `node`'s element is in so that it shows (by
    /// as little as shows it all; its start when it is longer).
    pub(crate) fn show(&self, tree: u32, node: NodeId) -> Result<()> {
        let s = self.snapshot();
        if s.tree != tree {
            return Err(gone());
        }
        let e = s.element(node).ok_or_else(gone)?;
        let Some((scroller, sc)) = e.scroller.and_then(|n| s.scroller(n).map(|sc| (n, sc))) else {
            return Ok(());
        };
        let ((rx, ry), (sx, sy)) = room(sc.axis, sc.state);
        // Measured in from the start edge, as the offset runs.
        let flip = |r: Rect| {
            if s.rtl {
                Rect::new(-(r.x + r.w), r.y, r.w, r.h)
            } else {
                r
            }
        };
        let (v, r) = (flip(sc.rect), flip(e.rect));
        let by = |start: f32, len: f32, v_start: f32, v_len: f32| -> f32 {
            if start < v_start {
                start - v_start
            } else if start + len > v_start + v_len {
                ((start + len) - (v_start + v_len)).min(start - v_start)
            } else {
                0.0
            }
        };
        let mut at = sc.state.offset;
        if sx {
            at.0 = (at.0 + by(r.x, r.w, v.x, v.w)).clamp(0.0, rx);
        }
        if sy {
            at.1 = (at.1 + by(r.y, r.h, v.y, v.h)).clamp(0.0, ry);
        }
        if at == sc.state.offset {
            return Ok(());
        }
        self.act(Event::Scroll(scroller, at), false)
    }
}

/// UI Automation's ids and values for a change of state.
fn property(p: &Property) -> (UIA_PROPERTY_ID, VARIANT, VARIANT) {
    let text = |s: &str| VARIANT::from(BSTR::from(s));
    match p {
        Property::Name(a, b) => (UIA_NamePropertyId, text(a), text(b)),
        Property::HelpText(a, b) => (UIA_HelpTextPropertyId, text(a), text(b)),
        Property::Enabled(a, b) => (UIA_IsEnabledPropertyId, (*a).into(), (*b).into()),
        Property::Toggle(a, b) => (
            UIA_ToggleToggleStatePropertyId,
            toggle_state(*a).0.into(),
            toggle_state(*b).0.into(),
        ),
        Property::Selected(a, b) => (
            UIA_SelectionItemIsSelectedPropertyId,
            (*a).into(),
            (*b).into(),
        ),
        Property::Expanded(a, b) => (
            UIA_ExpandCollapseExpandCollapseStatePropertyId,
            expansion(*a).0.into(),
            expansion(*b).0.into(),
        ),
        Property::RangeValue(a, b) => (UIA_RangeValueValuePropertyId, (*a).into(), (*b).into()),
        Property::Value(a, b) => (UIA_ValueValuePropertyId, text(a), text(b)),
    }
}

fn toggle_state(c: Option<Checked>) -> ToggleState {
    match c {
        Some(Checked::On) => ToggleState_On,
        Some(Checked::Mixed) => ToggleState_Indeterminate,
        Some(Checked::Off) | None => ToggleState_Off,
    }
}

fn expansion(on: bool) -> ExpandCollapseState {
    if on {
        ExpandCollapseState_Expanded
    } else {
        ExpandCollapseState_Collapsed
    }
}

pub(crate) fn control_type(c: Control) -> UIA_CONTROLTYPE_ID {
    match c {
        Control::Button => UIA_ButtonControlTypeId,
        Control::CheckBox => UIA_CheckBoxControlTypeId,
        Control::ComboBox => UIA_ComboBoxControlTypeId,
        Control::Edit => UIA_EditControlTypeId,
        Control::Group => UIA_GroupControlTypeId,
        Control::List => UIA_ListControlTypeId,
        Control::ListItem => UIA_ListItemControlTypeId,
        Control::Menu => UIA_MenuControlTypeId,
        Control::MenuItem => UIA_MenuItemControlTypeId,
        Control::Pane => UIA_PaneControlTypeId,
        Control::ProgressBar => UIA_ProgressBarControlTypeId,
        Control::RadioButton => UIA_RadioButtonControlTypeId,
        Control::Slider => UIA_SliderControlTypeId,
        Control::Spinner => UIA_SpinnerControlTypeId,
        Control::Tab => UIA_TabControlTypeId,
        Control::TabItem => UIA_TabItemControlTypeId,
        Control::Text => UIA_TextControlTypeId,
        Control::TitleBar => UIA_TitleBarControlTypeId,
        Control::ToolTip => UIA_ToolTipControlTypeId,
    }
}

fn pattern_of(id: UIA_PATTERN_ID) -> Option<Pattern> {
    Some(match id {
        UIA_InvokePatternId => Pattern::Invoke,
        UIA_TogglePatternId => Pattern::Toggle,
        UIA_ValuePatternId => Pattern::Value,
        UIA_RangeValuePatternId => Pattern::RangeValue,
        UIA_SelectionPatternId => Pattern::Selection,
        UIA_SelectionItemPatternId => Pattern::SelectionItem,
        UIA_ExpandCollapsePatternId => Pattern::ExpandCollapse,
        UIA_ScrollPatternId => Pattern::Scroll,
        UIA_ScrollItemPatternId => Pattern::ScrollItem,
        UIA_TextPatternId => Pattern::Text,
        _ => return None,
    })
}

/// A one-dimensional array of `values`, of type `vt`; `put` gives what
/// `SafeArrayPutElement` takes for each.
///
/// # Safety
///
/// `vt` is the type of the values, and `put` gives a pointer to one
/// (VT_I4, VT_R8) or the interface itself (VT_UNKNOWN).
unsafe fn array<T>(
    vt: VARENUM,
    values: &[T],
    put: impl Fn(&T) -> *const core::ffi::c_void,
) -> Result<*mut SAFEARRAY> {
    // SAFETY: the array is made with room for every value, each copied in
    // (the array takes its own reference of an interface).
    unsafe {
        let a = SafeArrayCreateVector(vt, 0, values.len() as u32);
        if a.is_null() {
            return Err(Error::from_thread());
        }
        for (i, v) in values.iter().enumerate() {
            SafeArrayPutElement(a, &(i as i32), put(v))?;
        }
        Ok(a)
    }
}

/// A vector of 32-bit integers (a runtime id).
fn ints(values: &[i32]) -> Result<*mut SAFEARRAY> {
    // SAFETY: VT_I4 takes a pointer to each value.
    unsafe { array(VT_I4, values, |v| std::ptr::from_ref(v).cast()) }
}

/// A vector of doubles (rectangles: left, top, width, height each).
pub(crate) fn doubles(values: &[f64]) -> Result<*mut SAFEARRAY> {
    // SAFETY: VT_R8 takes a pointer to each value.
    unsafe { array(VT_R8, values, |v| std::ptr::from_ref(v).cast()) }
}

/// A vector of interfaces (elements, text ranges).
pub(crate) fn unknowns(values: &[IUnknown]) -> Result<*mut SAFEARRAY> {
    // SAFETY: VT_UNKNOWN takes the interface pointer itself.
    unsafe { array(VT_UNKNOWN, values, |v| v.as_raw().cast_const()) }
}

/// A text's length in UTF-16 units.
pub(crate) fn text_len(view: &dyn TextView) -> usize {
    view.text().encode_utf16().count()
}

/// The window's fragment root.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    Agile = false
)]
struct Root {
    hub: Weak<Hub>,
    hwnd: HWND,
    /// The part shown apart whose root it is; none: the window's.
    part: Option<NodeId>,
}

impl Root {
    fn hub(&self) -> Result<Rc<Hub>> {
        self.hub.upgrade().ok_or_else(gone)
    }
}

fn options() -> ProviderOptions {
    ProviderOptions(ProviderOptions_ServerSideProvider.0 | ProviderOptions_UseComThreading.0)
}

impl IRawElementProviderSimple_Impl for Root_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, _id: UIA_PATTERN_ID) -> Result<IUnknown> {
        none()
    }

    fn GetPropertyValue(&self, _id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        // The window's own provider says what the window is.
        Ok(VARIANT::default())
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // SAFETY: the root's own window.
        unsafe { UiaHostProviderFromHwnd(self.hwnd) }
    }
}

impl IRawElementProviderFragment_Impl for Root_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let hub = self.hub()?;
        let s = hub.snapshot();
        let i = match direction {
            NavigateDirection_FirstChild => s.roots_of(self.part).first(),
            NavigateDirection_LastChild => s.roots_of(self.part).last(),
            // The window's own provider knows its parent and siblings.
            _ => None,
        };
        match i {
            Some(&i) => hub.fragment(&s, i),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        // A window's root: UI Automation names it by its window.
        Ok(std::ptr::null_mut())
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        // The window's own provider gives its frame.
        Ok(UiaRect::default())
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(self.to_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Root_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let hub = self.hub()?;
        let s = hub.snapshot();
        let (x, y) = hub.window_point(self.part, x, y);
        match s.at(self.part, x, y) {
            Some(i) => hub.fragment(&s, i),
            None => none(),
        }
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let hub = self.hub()?;
        let s = hub.snapshot();
        match hub.focused(&s).filter(|&i| s.get(i).part == self.part) {
            Some(i) => hub.fragment(&s, i),
            None => none(),
        }
    }
}

/// An element of the window.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IInvokeProvider,
    IToggleProvider,
    IValueProvider,
    IRangeValueProvider,
    ISelectionProvider,
    ISelectionItemProvider,
    IExpandCollapseProvider,
    IScrollProvider,
    IScrollItemProvider,
    ITextProvider,
    Agile = false
)]
struct Item {
    hub: Weak<Hub>,
    tree: u32,
    node: NodeId,
    /// The root it was made under. UI Automation names an element by its
    /// root's window, also when it is told to let go of one that went.
    root: IRawElementProviderSimple,
    _counted: Counted,
}

/// The elements' providers there are, those UI Automation alone still holds
/// among them.
static ITEMS: AtomicUsize = AtomicUsize::new(0);

/// How many there are now: those of the elements that show and that a client
/// has read, once what went is let go of.
pub fn held() -> usize {
    ITEMS.load(Ordering::Relaxed)
}

struct Counted;

impl Counted {
    fn new() -> Self {
        ITEMS.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        ITEMS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// What a request reads: the window's side, the elements now, and which
/// is this one.
struct Here {
    hub: Rc<Hub>,
    s: Rc<Snapshot>,
    i: usize,
}

impl Here {
    fn element(&self) -> &Element {
        self.s.get(self.i)
    }

    fn node(&self) -> NodeId {
        self.element().access.node
    }

    /// Acts only when enabled.
    fn enabled(&self) -> Result<()> {
        if self.element().access.enabled {
            Ok(())
        } else {
            Err(not_enabled())
        }
    }

    /// Invokes it at once, unless `already` (a chosen tab, an open list).
    fn invoke_unless(&self, already: bool) -> Result<()> {
        self.enabled()?;
        if already {
            return Ok(());
        }
        self.hub
            .act(Event::Invoke(self.node(), By::Automation), false)
    }

    fn range(&self) -> Result<Range> {
        self.element().access.range.ok_or_else(invalid)
    }

    /// How this scroll node scrolls.
    fn scroll(&self) -> Result<(ScrollAxis, ScrollState)> {
        self.element().scroll.ok_or_else(invalid)
    }

    fn text_view(&self) -> Result<Rc<dyn TextView>> {
        self.element().access.text.clone().ok_or_else(invalid)
    }

    /// Whether its value cannot be set as text: only a field's and a combo
    /// box's one types in (enabled) can.
    fn read_only(&self) -> bool {
        let a = &self.element().access;
        match a.role {
            Role::Edit | Role::ComboBox => a.text.is_none() || !a.enabled,
            _ => true,
        }
    }
}

impl Item {
    fn here(&self) -> Result<Here> {
        let hub = self.hub.upgrade().ok_or_else(gone)?;
        let s = hub.snapshot();
        if s.tree != self.tree {
            return Err(gone());
        }
        let i = s.find(self.node).ok_or_else(gone)?;
        Ok(Here { hub, s, i })
    }
}

impl IRawElementProviderSimple_Impl for Item_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(options())
    }

    fn GetPatternProvider(&self, id: UIA_PATTERN_ID) -> Result<IUnknown> {
        let here = self.here()?;
        let Some(p) = pattern_of(id) else {
            return none();
        };
        if !here.element().supports(p) {
            return none();
        }
        Ok(match p {
            Pattern::Invoke => self.to_interface::<IInvokeProvider>().into(),
            Pattern::Toggle => self.to_interface::<IToggleProvider>().into(),
            Pattern::Value => self.to_interface::<IValueProvider>().into(),
            Pattern::RangeValue => self.to_interface::<IRangeValueProvider>().into(),
            Pattern::Selection => self.to_interface::<ISelectionProvider>().into(),
            Pattern::SelectionItem => self.to_interface::<ISelectionItemProvider>().into(),
            Pattern::ExpandCollapse => self.to_interface::<IExpandCollapseProvider>().into(),
            Pattern::Scroll => self.to_interface::<IScrollProvider>().into(),
            Pattern::ScrollItem => self.to_interface::<IScrollItemProvider>().into(),
            Pattern::Text => self.to_interface::<ITextProvider>().into(),
        })
    }

    fn GetPropertyValue(&self, id: UIA_PROPERTY_ID) -> Result<VARIANT> {
        let here = self.here()?;
        let e = here.element();
        let a = &e.access;
        let text = |s: &str| VARIANT::from(BSTR::from(s));
        Ok(match id {
            UIA_ControlTypePropertyId => control_type(e.control()).0.into(),
            UIA_NamePropertyId => text(&a.name),
            UIA_HelpTextPropertyId if !a.description.is_empty() => text(&a.description),
            UIA_LocalizedControlTypePropertyId => {
                let words = &here.s.words;
                let word = match a.role {
                    Role::Switch => &words.switch,
                    Role::Alert => &words.alert,
                    Role::Status => &words.status,
                    // UI Automation's own word for the control type.
                    _ => return Ok(VARIANT::default()),
                };
                if word.is_empty() {
                    VARIANT::default()
                } else {
                    text(word)
                }
            }
            UIA_IsEnabledPropertyId => a.enabled.into(),
            UIA_IsKeyboardFocusablePropertyId => {
                (!here.hub.focusable(&here.s, here.i).is_empty()).into()
            }
            UIA_HasKeyboardFocusPropertyId => (here.hub.focused(&here.s) == Some(here.i)).into(),
            UIA_IsControlElementPropertyId => true.into(),
            // UI Automation: a title bar is not content.
            UIA_IsContentElementPropertyId => (a.role != Role::TitleBar).into(),
            // Within the window: what its scroll viewports hide, or all
            // of it while it is minimized.
            UIA_IsOffscreenPropertyId => (!e.shows() || here.hub.minimized()).into(),
            UIA_OrientationPropertyId => match a.role {
                Role::TabList | Role::Slider => OrientationType_Horizontal.0.into(),
                _ => VARIANT::default(),
            },
            UIA_LiveSettingPropertyId => match live(a.role) {
                Some(Live::Polite) => Polite.0.into(),
                Some(Live::Assertive) => Assertive.0.into(),
                None => VARIANT::default(),
            },
            UIA_IsDialogPropertyId => (a.role == Role::Dialog).into(),
            UIA_HeadingLevelPropertyId => match a.role {
                Role::Heading => HeadingLevel1.0.into(),
                _ => HeadingLevel_None.0.into(),
            },
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        // Not a window's root: no host.
        none()
    }
}

impl IRawElementProviderFragment_Impl for Item_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let here = self.here()?;
        let (hub, s, i) = (&here.hub, &here.s, here.i);
        let e = s.get(i);
        let to = match direction {
            NavigateDirection_Parent => {
                return match e.parent {
                    Some(p) => hub.fragment(s, p),
                    None => hub.root_of(e.part).cast(),
                };
            }
            NavigateDirection_FirstChild => e.children.first().copied(),
            NavigateDirection_LastChild => e.children.last().copied(),
            NavigateDirection_NextSibling | NavigateDirection_PreviousSibling => {
                let list = s.siblings(i);
                let at = list.iter().position(|&x| x == i);
                at.and_then(|at| {
                    if direction == NavigateDirection_NextSibling {
                        list.get(at + 1).copied()
                    } else {
                        at.checked_sub(1).and_then(|b| list.get(b).copied())
                    }
                })
            }
            _ => None,
        };
        match to {
            Some(t) => hub.fragment(s, t),
            None => none(),
        }
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let (index, generation) = self.node.parts();
        // Numbers to UI Automation: their bits as they are.
        ints(&[
            UiaAppendRuntimeId as i32,
            self.tree as i32,
            index as i32,
            generation as i32,
        ])
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let here = self.here()?;
        let e = here.element();
        if !e.shows() {
            return Ok(UiaRect::default());
        }
        Ok(here.hub.screen_rect(e.part, e.visible()))
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        let here = self.here()?;
        let Some(&node) = here.hub.focusable(&here.s, here.i).first() else {
            return Err(invalid());
        };
        here.hub.window()?.focus_node(node);
        Ok(())
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        match self.here() {
            Ok(here) => here.hub.root_of(here.element().part).cast(),
            Err(_) => self.root.cast(),
        }
    }
}

impl IInvokeProvider_Impl for Item_Impl {
    fn Invoke(&self) -> Result<()> {
        let here = self.here()?;
        here.enabled()?;
        // From the message loop: an invoke may open what waits for the user.
        here.hub.act(Event::Invoke(self.node, By::Automation), true)
    }
}

impl IToggleProvider_Impl for Item_Impl {
    fn Toggle(&self) -> Result<()> {
        let here = self.here()?;
        let a = &here.element().access;
        // A radio button is only ever turned on.
        let on = a.role == Role::RadioButton && a.selected == Some(true);
        here.invoke_unless(on)
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        let here = self.here()?;
        let a = &here.element().access;
        if a.role == Role::RadioButton {
            let on = a.selected == Some(true);
            return Ok(toggle_state(Some(if on {
                Checked::On
            } else {
                Checked::Off
            })));
        }
        Ok(toggle_state(a.checked))
    }
}

impl IValueProvider_Impl for Item_Impl {
    fn SetValue(&self, value: &PCWSTR) -> Result<()> {
        let here = self.here()?;
        here.enabled()?;
        if here.read_only() {
            return Err(invalid());
        }
        // SAFETY: UI Automation's string, NUL-terminated, alive for the call.
        let text = unsafe { value.to_string() }.map_err(|_| Error::from_hresult(E_INVALIDARG))?;
        here.hub
            .act(Event::SetValue(self.node, Value::Text(text)), false)
    }

    fn Value(&self) -> Result<BSTR> {
        let here = self.here()?;
        let a = &here.element().access;
        let v = match &a.text {
            Some(t) => t.text(),
            None => a.value.clone().unwrap_or_default(),
        };
        Ok(BSTR::from(v))
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        Ok(self.here()?.read_only().into())
    }
}

impl IRangeValueProvider_Impl for Item_Impl {
    fn SetValue(&self, value: f64) -> Result<()> {
        let here = self.here()?;
        here.enabled()?;
        let r = here.range()?;
        if here.element().access.role == Role::ProgressBar {
            return Err(invalid());
        }
        if !(r.min..=r.max).contains(&value) {
            return Err(Error::from_hresult(E_INVALIDARG));
        }
        here.hub
            .act(Event::SetValue(self.node, Value::Number(value)), false)
    }

    fn Value(&self) -> Result<f64> {
        Ok(self.here()?.range()?.value)
    }

    fn IsReadOnly(&self) -> Result<BOOL> {
        let here = self.here()?;
        let a = &here.element().access;
        Ok((a.role == Role::ProgressBar || !a.enabled).into())
    }

    fn Maximum(&self) -> Result<f64> {
        Ok(self.here()?.range()?.max)
    }

    fn Minimum(&self) -> Result<f64> {
        Ok(self.here()?.range()?.min)
    }

    fn LargeChange(&self) -> Result<f64> {
        let here = self.here()?;
        let r = here.range()?;
        // What Page Up and Page Down move it by.
        Ok(here.element().access.page.unwrap_or(r.step))
    }

    fn SmallChange(&self) -> Result<f64> {
        Ok(self.here()?.range()?.step)
    }
}

impl ISelectionProvider_Impl for Item_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let here = self.here()?;
        let s = &here.s;
        let chosen: Vec<IUnknown> = here
            .element()
            .children
            .iter()
            .filter(|&&c| s.get(c).access.selected == Some(true))
            .map(|&c| here.hub.item(s.tree, s.get(c).access.node).into())
            .collect();
        unknowns(&chosen)
    }

    fn CanSelectMultiple(&self) -> Result<BOOL> {
        Ok(false.into())
    }

    fn IsSelectionRequired(&self) -> Result<BOOL> {
        let here = self.here()?;
        let s = &here.s;
        // Tabs always have one chosen; a list once one is.
        let required = here.element().access.role == Role::TabList
            || here
                .element()
                .children
                .iter()
                .any(|&c| s.get(c).access.selected == Some(true));
        Ok(required.into())
    }
}

impl ISelectionItemProvider_Impl for Item_Impl {
    fn Select(&self) -> Result<()> {
        let here = self.here()?;
        let on = here.element().access.selected == Some(true);
        here.invoke_unless(on)
    }

    fn AddToSelection(&self) -> Result<()> {
        let here = self.here()?;
        // One at a time: only the one chosen already may be added.
        if here.element().access.selected == Some(true) {
            Ok(())
        } else {
            Err(invalid())
        }
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        let here = self.here()?;
        if here.element().access.selected == Some(true) {
            Err(invalid())
        } else {
            Ok(())
        }
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok((self.here()?.element().access.selected == Some(true)).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        let here = self.here()?;
        let s = &here.s;
        match here.element().parent {
            Some(p) if s.get(p).supports(Pattern::Selection) => {
                Ok(here.hub.item(s.tree, s.get(p).access.node))
            }
            _ => none(),
        }
    }
}

impl IExpandCollapseProvider_Impl for Item_Impl {
    fn Expand(&self) -> Result<()> {
        let here = self.here()?;
        let open = here.element().access.expanded == Some(true);
        here.invoke_unless(open)
    }

    fn Collapse(&self) -> Result<()> {
        let here = self.here()?;
        let open = here.element().access.expanded == Some(true);
        here.invoke_unless(!open)
    }

    fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
        Ok(expansion(
            self.here()?.element().access.expanded == Some(true),
        ))
    }
}

/// A scroll node's room each way (DIPs), and which ways it scrolls.
fn room(axis: ScrollAxis, state: ScrollState) -> ((f32, f32), (bool, bool)) {
    let (h, v) = axis.scrolls();
    let x = (state.extent.w - state.viewport.w).max(0.0);
    let y = (state.extent.h - state.viewport.h).max(0.0);
    ((x, y), (h && x > 0.0, v && y > 0.0))
}

fn percent(offset: f32, room: f32, scrolls: bool) -> f64 {
    if scrolls {
        f64::from((offset / room * 100.0).clamp(0.0, 100.0))
    } else {
        UIA_ScrollPatternNoScroll
    }
}

fn view_size(view: f32, extent: f32, scrolls: bool) -> f64 {
    if scrolls && extent > 0.0 {
        f64::from((view / extent * 100.0).clamp(0.0, 100.0))
    } else {
        100.0
    }
}

/// How far an amount moves: a line (the wheel's), a page (the viewport
/// less a line).
fn amount(a: ScrollAmount, line: f32, page: f32) -> f32 {
    match a {
        ScrollAmount_SmallIncrement => line,
        ScrollAmount_SmallDecrement => -line,
        ScrollAmount_LargeIncrement => page,
        ScrollAmount_LargeDecrement => -page,
        _ => 0.0,
    }
}

impl IScrollProvider_Impl for Item_Impl {
    fn Scroll(&self, horizontal: ScrollAmount, vertical: ScrollAmount) -> Result<()> {
        let here = self.here()?;
        let (axis, state) = here.scroll()?;
        let ((rx, ry), (sx, sy)) = room(axis, state);
        if (!sx && horizontal != ScrollAmount_NoAmount)
            || (!sy && vertical != ScrollAmount_NoAmount)
        {
            return Err(invalid());
        }
        let line = here
            .element()
            .access
            .range
            .map_or(WHEEL_LINE, |r| r.step as f32);
        let x = state.offset.0 + amount(horizontal, line, (state.viewport.w - line).max(line));
        let y = state.offset.1 + amount(vertical, line, (state.viewport.h - line).max(line));
        here.hub.act(
            Event::Scroll(self.node, (x.clamp(0.0, rx), y.clamp(0.0, ry))),
            false,
        )
    }

    fn SetScrollPercent(&self, horizontal: f64, vertical: f64) -> Result<()> {
        let here = self.here()?;
        let (axis, state) = here.scroll()?;
        let ((rx, ry), (sx, sy)) = room(axis, state);
        let to = |pct: f64, room: f32, scrolls: bool, at: f32| -> Result<f32> {
            if pct == UIA_ScrollPatternNoScroll {
                return Ok(at);
            }
            if !scrolls {
                return Err(invalid());
            }
            if !(0.0..=100.0).contains(&pct) {
                return Err(Error::from_hresult(E_INVALIDARG));
            }
            Ok((pct / 100.0) as f32 * room)
        };
        let x = to(horizontal, rx, sx, state.offset.0)?;
        let y = to(vertical, ry, sy, state.offset.1)?;
        here.hub.act(Event::Scroll(self.node, (x, y)), false)
    }

    fn HorizontalScrollPercent(&self) -> Result<f64> {
        let (axis, state) = self.here()?.scroll()?;
        let ((rx, _), (sx, _)) = room(axis, state);
        Ok(percent(state.offset.0, rx, sx))
    }

    fn VerticalScrollPercent(&self) -> Result<f64> {
        let (axis, state) = self.here()?.scroll()?;
        let ((_, ry), (_, sy)) = room(axis, state);
        Ok(percent(state.offset.1, ry, sy))
    }

    fn HorizontalViewSize(&self) -> Result<f64> {
        let (axis, state) = self.here()?.scroll()?;
        let (_, (sx, _)) = room(axis, state);
        Ok(view_size(state.viewport.w, state.extent.w, sx))
    }

    fn VerticalViewSize(&self) -> Result<f64> {
        let (axis, state) = self.here()?.scroll()?;
        let (_, (_, sy)) = room(axis, state);
        Ok(view_size(state.viewport.h, state.extent.h, sy))
    }

    fn HorizontallyScrollable(&self) -> Result<BOOL> {
        let (axis, state) = self.here()?.scroll()?;
        Ok(room(axis, state).1 .0.into())
    }

    fn VerticallyScrollable(&self) -> Result<BOOL> {
        let (axis, state) = self.here()?.scroll()?;
        Ok(room(axis, state).1 .1.into())
    }
}

impl IScrollItemProvider_Impl for Item_Impl {
    fn ScrollIntoView(&self) -> Result<()> {
        let hub = self.hub.upgrade().ok_or_else(gone)?;
        hub.show(self.tree, self.node)
    }
}

impl ITextProvider_Impl for Item_Impl {
    fn GetSelection(&self) -> Result<*mut SAFEARRAY> {
        let here = self.here()?;
        let (a, b) = here.text_view()?.selection();
        let r = text_range(&here.hub, self.tree, self.node, a, b);
        unknowns(&[r.into()])
    }

    fn GetVisibleRanges(&self) -> Result<*mut SAFEARRAY> {
        let here = self.here()?;
        let len = text_len(&*here.text_view()?);
        let r = text_range(&here.hub, self.tree, self.node, 0, len);
        unknowns(&[r.into()])
    }

    fn RangeFromChild(&self, _child: Ref<IRawElementProviderSimple>) -> Result<ITextRangeProvider> {
        // A field's text holds no elements.
        Err(invalid())
    }

    fn RangeFromPoint(&self, point: &UiaPoint) -> Result<ITextRangeProvider> {
        let here = self.here()?;
        let view = here.text_view()?;
        let (x, y) = here.hub.window_point(here.element().part, point.x, point.y);
        let at = view.offset_at(x, y);
        Ok(text_range(&here.hub, self.tree, self.node, at, at))
    }

    fn DocumentRange(&self) -> Result<ITextRangeProvider> {
        let here = self.here()?;
        let len = text_len(&*here.text_view()?);
        Ok(text_range(&here.hub, self.tree, self.node, 0, len))
    }

    fn SupportedTextSelection(&self) -> Result<SupportedTextSelection> {
        Ok(SupportedTextSelection_Single)
    }
}
