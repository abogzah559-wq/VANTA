//! The maker COM asks for ("class factory"), and the effect's name in
//! Windows.

use std::ffi::c_void;

use windows::core::{implement, IUnknown, Interface, Ref, Result, BOOL, GUID, HRESULT};
use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};

use crate::effect::Effect;
use crate::object::Object;
use crate::Counted;

/// The effect's class: what stands in the registry for the microphone.
pub const EFFECT: GUID = GUID::from_u128(0x5b0b6d0c_7a2e_4c1f_9f53_1d8a7e94c0b2);

/// # Safety
/// As COM asks: the pointers are valid, or null.
pub unsafe fn maker(
    class: *const GUID,
    interface: *const GUID,
    object: *mut *mut c_void,
) -> HRESULT {
    if class.is_null() || interface.is_null() || object.is_null() {
        return E_POINTER;
    }
    // SAFETY: not null; the caller's.
    unsafe {
        *object = std::ptr::null_mut();
        if *class != EFFECT {
            return CLASS_E_CLASSNOTAVAILABLE;
        }
        let maker: IClassFactory = Maker {
            _counted: Counted::new(),
        }
        .into();
        maker.query(interface, object)
    }
}

#[implement(IClassFactory)]
struct Maker {
    _counted: Counted,
}

impl IClassFactory_Impl for Maker_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        interface: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if interface.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: not null; the caller's, as is the whole it is to be a part
        // of.
        unsafe {
            *object = std::ptr::null_mut();
            Object::make(Effect::new(), outer, interface, object)
        }
    }

    fn LockServer(&self, lock: BOOL) -> Result<()> {
        use std::sync::atomic::Ordering;
        if lock.as_bool() {
            crate::OBJECTS.fetch_add(1, Ordering::Relaxed);
        } else {
            crate::OBJECTS.fetch_sub(1, Ordering::Relaxed);
        }
        Ok(())
    }
}
