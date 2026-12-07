//! Growing an element while the pointer is over it (or over one of its
//! ancestors), the way a dock's icons do: the rule `… | HoverScale=1.25`.
//!
//! Everything here runs on the element's own XAML thread: the handlers are
//! added while styling (through that thread's dispatcher) and called by
//! XAML on it. The growing itself is the compositor's, so it costs the
//! thread nothing while it plays.
//!
//! Windows' XAML has no ready-made Rust bindings, so the three things used
//! of it are spelt out here from the Windows SDK's own description
//! (`windows.ui.xaml.idl`, `windows.ui.xaml.hosting.idl`,
//! `windows.ui.xaml.input.idl`): the places of `IUIElement`'s methods in
//! its table, the statics of `ElementCompositionPreview`, and the pointer
//! handler's shape.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use windows::core::{
    implement, interface, IInspectable, IUnknown, Interface, GUID, HRESULT, HSTRING,
};
use windows::Foundation::{Size, TimeSpan};
use windows::Win32::Foundation::S_OK;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::UI::Composition::Visual;
use windows_numerics::Vector3;

/// How long growing and shrinking take: 150 ms, in 100 ns ticks.
const TIME: TimeSpan = TimeSpan {
    Duration: 1_500_000,
};

/// `Windows.UI.Xaml.IUIElement`.
const IID_UI_ELEMENT: GUID = GUID::from_u128(0x676D0BE9_B65C_41C6_BA40_58CF87F201C1);

/// Where `IUIElement`'s methods sit in its table: after the six every
/// WinRT interface starts with, in the order the SDK lists them.
mod slot {
    const FIRST: usize = 6;
    pub(super) const RENDER_SIZE: usize = FIRST + 17;
    pub(super) const ADD_ENTERED: usize = FIRST + 57;
    pub(super) const ADD_EXITED: usize = FIRST + 59;
    pub(super) const ADD_CAPTURE_LOST: usize = FIRST + 61;
    pub(super) const ADD_CANCELED: usize = FIRST + 63;
}

#[interface("08C92B38-EC99-4C55-BC85-A1C180B27646")]
unsafe trait IElementCompositionPreviewStatics: windows::core::IUnknown {
    unsafe fn GetIids(&self, count: *mut u32, iids: *mut *mut GUID) -> HRESULT;
    unsafe fn GetRuntimeClassName(&self, name: *mut *mut c_void) -> HRESULT;
    unsafe fn GetTrustLevel(&self, level: *mut i32) -> HRESULT;
    unsafe fn GetElementVisual(&self, element: *mut c_void, visual: *mut *mut c_void) -> HRESULT;
}

/// `Windows.UI.Xaml.Input.PointerEventHandler`.
#[interface("E4385929-C004-4BCF-8970-359486E39F88")]
unsafe trait IPointerEventHandler: windows::core::IUnknown {
    unsafe fn Invoke(&self, sender: *mut c_void, args: *mut c_void) -> HRESULT;
}

/// A XAML element, held by its `IUIElement`.
#[derive(Clone)]
pub(crate) struct Element(IUnknown);

type AddHandler = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> HRESULT;
type RemoveHandler = unsafe extern "system" fn(*mut c_void, i64) -> HRESULT;
type GetSize = unsafe extern "system" fn(*mut c_void, *mut Size) -> HRESULT;

impl Element {
    pub(crate) fn of(object: &IInspectable) -> Option<Self> {
        let mut p = std::ptr::null_mut();
        // SAFETY: an out pointer; the result is owned (wrapped below).
        unsafe {
            object.query(&IID_UI_ELEMENT, &mut p).ok().ok()?;
            (!p.is_null()).then(|| Self(IUnknown::from_raw(p)))
        }
    }

    /// The method at `slot` of the element's table.
    ///
    /// # Safety
    /// `F` must be the true shape of that method.
    unsafe fn method<F: Copy>(&self, slot: usize) -> F {
        // SAFETY: a COM object starts with a pointer to its table of
        // methods, and `IUIElement`'s has more than `slot` of them.
        unsafe {
            let table = *(self.0.as_raw() as *const *const *const c_void);
            std::mem::transmute_copy(&*table.add(slot))
        }
    }

    fn render_size(&self) -> Size {
        let mut size = Size::default();
        // SAFETY: `get_RenderSize`, with a live out value.
        unsafe {
            let get: GetSize = self.method(slot::RENDER_SIZE);
            let _ = get(self.0.as_raw(), &mut size);
        }
        size
    }

    /// Adds `handler` with the adder at `slot`; the token to take it away.
    fn add(&self, slot: usize, handler: &IPointerEventHandler) -> Option<i64> {
        let mut token = 0i64;
        // SAFETY: an event adder of `IUIElement` taking a pointer handler.
        unsafe {
            let add: AddHandler = self.method(slot);
            add(self.0.as_raw(), handler.as_raw(), &mut token)
                .is_ok()
                .then_some(token)
        }
    }

    /// Takes away what the adder at `slot` added (its remover follows it).
    fn remove(&self, slot: usize, token: i64) {
        // SAFETY: the remover of the same event.
        unsafe {
            let remove: RemoveHandler = self.method(slot + 1);
            let _ = remove(self.0.as_raw(), token);
        }
    }

    /// What the compositor draws for the element.
    fn visual(&self) -> Option<Visual> {
        // SAFETY: the statics of a system class; the out pointer is owned
        // (wrapped below).
        unsafe {
            let statics: IElementCompositionPreviewStatics = RoGetActivationFactory(
                &HSTRING::from("Windows.UI.Xaml.Hosting.ElementCompositionPreview"),
            )
            .ok()?;
            let mut p = std::ptr::null_mut();
            statics
                .GetElementVisual(self.0.as_raw(), &mut p)
                .ok()
                .ok()?;
            (!p.is_null()).then(|| Visual::from_raw(p))
        }
    }
}

/// Animates `target` to `scale`, growing upwards from the middle of its
/// bottom edge (what is under it, like a running mark, stays clear).
fn scale_to(target: &Element, scale: f32) -> windows::core::Result<()> {
    let Some(visual) = target.visual() else {
        return Ok(());
    };
    let size = target.render_size();
    visual.SetCenterPoint(Vector3 {
        X: size.Width / 2.0,
        Y: size.Height,
        Z: 0.0,
    })?;
    let animation = visual.Compositor()?.CreateVector3KeyFrameAnimation()?;
    animation.InsertKeyFrame(
        1.0,
        Vector3 {
            X: scale,
            Y: scale,
            Z: 1.0,
        },
    )?;
    animation.SetDuration(TIME)?;
    visual.StartAnimation(&HSTRING::from("Scale"), &animation)
}

/// What XAML calls when the pointer comes or goes: the target grows to
/// `scale`.
#[implement(IPointerEventHandler)]
struct Handler {
    target: Element,
    scale: f32,
}

impl IPointerEventHandler_Impl for Handler_Impl {
    unsafe fn Invoke(&self, _sender: *mut c_void, _args: *mut c_void) -> HRESULT {
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = scale_to(&self.target, self.scale);
        }));
        S_OK
    }
}

struct Hover {
    /// The element the pointer is watched on.
    source: Element,
    /// The element that grows.
    target: Element,
    /// Each event's adder and the token it gave.
    tokens: Vec<(usize, i64)>,
}

thread_local! {
    /// By the handle of the element that grows.
    static HOVERS: RefCell<HashMap<u64, Hover>> = RefCell::new(HashMap::new());
}

/// Makes `target` grow to `scale` while the pointer is over `source`.
/// True when it is set (now or before).
pub(crate) fn add(handle: u64, source: &Element, target: &Element, scale: f32) -> bool {
    HOVERS.with(|hovers| {
        let mut hovers = hovers.borrow_mut();
        if hovers.contains_key(&handle) {
            return true;
        }
        let grow: IPointerEventHandler = Handler {
            target: target.clone(),
            scale,
        }
        .into();
        let rest: IPointerEventHandler = Handler {
            target: target.clone(),
            scale: 1.0,
        }
        .into();
        let mut tokens = Vec::new();
        for (slot, handler) in [
            (slot::ADD_ENTERED, &grow),
            (slot::ADD_EXITED, &rest),
            (slot::ADD_CAPTURE_LOST, &rest),
            (slot::ADD_CANCELED, &rest),
        ] {
            if let Some(token) = source.add(slot, handler) {
                tokens.push((slot, token));
            }
        }
        if tokens.is_empty() {
            return false;
        }
        hovers.insert(
            handle,
            Hover {
                source: source.clone(),
                target: target.clone(),
                tokens,
            },
        );
        true
    })
}

fn remove(h: &Hover) {
    for (slot, token) in &h.tokens {
        h.source.remove(*slot, *token);
    }
    // Back to its own size, at once.
    if let Some(visual) = h.target.visual() {
        let _ = visual.StopAnimation(&HSTRING::from("Scale"));
        let _ = visual.SetScale(Vector3 {
            X: 1.0,
            Y: 1.0,
            Z: 1.0,
        });
    }
}

/// The rules changed: nothing grows any more (the new rules add what they
/// want again).
pub(crate) fn clear() {
    HOVERS.with(|hovers| {
        for (_, h) in hovers.borrow_mut().drain() {
            remove(&h);
        }
    });
}

/// The elements that grow on this thread, by their handles.
pub(crate) fn handles() -> Vec<u64> {
    HOVERS.with(|hovers| hovers.borrow().keys().copied().collect())
}

/// Forgets the elements that are gone from the tree.
pub(crate) fn prune(alive: impl Fn(u64) -> bool) {
    HOVERS.with(|hovers| hovers.borrow_mut().retain(|handle, _| alive(*handle)));
}
