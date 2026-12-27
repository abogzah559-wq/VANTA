//! The effect as a COM object. Windows' audio engine makes it a part of an
//! object of its own ("aggregation"), and refuses one that cannot be: so
//! this is made by hand, as `#[implement]` cannot do it.
//!
//! COM's rules for a part: whoever has one of its interfaces asks the whole
//! for the others and counts on the whole; only the whole has the part's own
//! [`IUnknown`], which knows the interfaces and counts the part itself. Made
//! alone, the part is its own whole.

use std::ffi::c_void;
use std::sync::atomic::{fence, AtomicU32, Ordering};

use windows::core::{IUnknown, IUnknown_Vtbl, Interface, Ref, Result, GUID, HRESULT};
use windows::Win32::Foundation::{
    CLASS_E_NOAGGREGATION, E_NOINTERFACE, E_NOTIMPL, E_POINTER, S_OK,
};
use windows::Win32::Media::Audio::Apo::{
    IAudioProcessingObject, IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectConfiguration_Vtbl, IAudioProcessingObjectRT,
    IAudioProcessingObjectRT_Vtbl, IAudioProcessingObject_Vtbl, IAudioSystemEffects,
    IAudioSystemEffects_Vtbl,
};
use windows_core::{ComObject, ComObjectInner, IUnknownImpl};

use crate::effect::Effect;

/// The object: an interface is the address of its table's place in it.
#[repr(C)]
pub struct Object<T> {
    own: &'static IUnknown_Vtbl,
    processing: &'static IAudioProcessingObject_Vtbl,
    configuring: &'static IAudioProcessingObjectConfiguration_Vtbl,
    running: &'static IAudioProcessingObjectRT_Vtbl,
    system: &'static IAudioSystemEffects_Vtbl,
    /// The whole this is a part of; not counted, as COM says: it outlives
    /// its parts.
    whole: *mut c_void,
    count: AtomicU32,
    pub this: T,
}

/// How far back from each table's place the object begins, in pointers.
impl Object<Effect> {
    const OWN: IUnknown_Vtbl = IUnknown_Vtbl {
        QueryInterface: own_query,
        AddRef: own_add,
        Release: own_release,
    };
    const PROCESSING: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl::new::<Self, -1>();
    const CONFIGURING: IAudioProcessingObjectConfiguration_Vtbl =
        IAudioProcessingObjectConfiguration_Vtbl::new::<Self, -2>();
    const RUNNING: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl::new::<Self, -3>();
    const SYSTEM: IAudioSystemEffects_Vtbl = IAudioSystemEffects_Vtbl::new::<Self, -4>();

    /// Makes an effect, a part of `whole` when there is one, and hands out
    /// its `interface`.
    ///
    /// # Safety
    /// `interface` and `object` are valid; `whole` outlives the effect.
    pub unsafe fn make(
        effect: Effect,
        whole: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        // SAFETY: the caller's.
        let wanted = unsafe { *interface };
        // A whole gets the part's own `IUnknown`: any other interface would
        // already ask the whole.
        if !whole.is_null() && wanted != IUnknown::IID {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let made = Box::into_raw(Box::new(Object {
            own: &Self::OWN,
            processing: &Self::PROCESSING,
            configuring: &Self::CONFIGURING,
            running: &Self::RUNNING,
            system: &Self::SYSTEM,
            whole: whole.as_ref().map_or(std::ptr::null_mut(), |w| w.as_raw()),
            count: AtomicU32::new(1),
            this: effect,
        }));
        // SAFETY: just made; this count of it goes at the end, and with it
        // the object when nobody took it.
        unsafe {
            if (*made).whole.is_null() {
                (*made).whole = made.cast();
            }
            let r = own_query(made.cast(), interface, object);
            own_release(made.cast());
            r.ok()
        }
    }

    /// The place of an interface's table.
    fn place(&self, interface: &GUID) -> Option<*mut c_void> {
        let place: *const c_void = match *interface {
            IUnknown::IID => (&raw const self.own).cast(),
            IAudioProcessingObject::IID => (&raw const self.processing).cast(),
            IAudioProcessingObjectConfiguration::IID => (&raw const self.configuring).cast(),
            IAudioProcessingObjectRT::IID => (&raw const self.running).cast(),
            IAudioSystemEffects::IID => (&raw const self.system).cast(),
            _ => return None,
        };
        Some(place.cast_mut())
    }
}

/// The part's own `IUnknown`: only its whole has it.
unsafe extern "system" fn own_query(
    this: *mut c_void,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: `this` is the object; the pointers are not null.
    unsafe {
        *object = std::ptr::null_mut();
        let Some(place) = (*this.cast::<Object<Effect>>()).place(&*interface) else {
            return E_NOINTERFACE;
        };
        // Counted by what is handed out: the whole, or this for its own.
        let table = *place.cast::<*const IUnknown_Vtbl>();
        ((*table).AddRef)(place);
        *object = place;
    }
    S_OK
}

unsafe extern "system" fn own_add(this: *mut c_void) -> u32 {
    // SAFETY: `this` is the object.
    let object = unsafe { &*this.cast::<Object<Effect>>() };
    object.count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn own_release(this: *mut c_void) -> u32 {
    let object = this.cast::<Object<Effect>>();
    // SAFETY: `this` is the object; after the last count nobody has it.
    unsafe {
        let left = (*object).count.fetch_sub(1, Ordering::Release) - 1;
        if left == 0 {
            fence(Ordering::Acquire);
            drop(Box::from_raw(object));
        }
        left
    }
}

/// What every interface but its own `IUnknown` does with COM's three calls:
/// the whole answers.
impl<T> IUnknownImpl for Object<T> {
    type Impl = T;

    fn get_impl(&self) -> &T {
        &self.this
    }

    fn get_impl_mut(&mut self) -> &mut T {
        &mut self.this
    }

    fn into_inner(self) -> T {
        self.this
    }

    unsafe fn QueryInterface(&self, interface: *const GUID, object: *mut *mut c_void) -> HRESULT {
        // SAFETY: the whole lives as long as its part; the pointers are the
        // caller's.
        unsafe {
            let table = *self.whole.cast::<*const IUnknown_Vtbl>();
            ((*table).QueryInterface)(self.whole, interface, object)
        }
    }

    fn AddRef(&self) -> u32 {
        // SAFETY: as above.
        unsafe {
            let table = *self.whole.cast::<*const IUnknown_Vtbl>();
            ((*table).AddRef)(self.whole)
        }
    }

    unsafe fn Release(object: *mut Self) -> u32 {
        // SAFETY: as above; `object` is not looked at after.
        unsafe {
            let whole = (*object).whole;
            let table = *whole.cast::<*const IUnknown_Vtbl>();
            ((*table).Release)(whole)
        }
    }

    fn is_reference_count_one(&self) -> bool {
        self.count.load(Ordering::Acquire) == 1
    }

    unsafe fn GetTrustLevel(&self, _: *mut i32) -> HRESULT {
        E_NOTIMPL
    }

    /// Nobody can ask for it: no type is made so.
    fn to_object(&self) -> ComObject<T>
    where
        T: ComObjectInner<Outer = Self>,
    {
        unreachable!()
    }
}

impl<T> std::ops::Deref for Object<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.this
    }
}
