//! Puts this library before DXGI's functions, and takes it out again.
//!
//! Every swap chain finds its functions through one table in `dxgi.dll`.
//! Four of its entries are replaced: the two that show a picture, and the
//! two that change the pictures' size, before which nothing of the game's
//! may be held. Before that everything is looked at: the table and what its
//! entries point to must lie in `dxgi.dll` itself. Where another program got
//! there first, nothing is touched.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::SeqCst};

use vanta_inside::page::Why;
use windows::core::{w, Interface, Result, HRESULT};
use windows::Win32::Foundation::{E_FAIL, HMODULE, HWND};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDeviceAndSwapChain, D3D11_CREATE_DEVICE_FLAG, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_DESC, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{VirtualProtect, PAGE_PROTECTION_FLAGS, PAGE_READWRITE};
use windows::Win32::System::ProcessStatus::{K32GetModuleInformation, MODULEINFO};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_POPUP,
};

use crate::copy;

/// Where the functions are in the table, counted from its beginning.
const fn place(offset: usize) -> usize {
    offset / size_of::<usize>()
}
const PRESENT: usize = place(std::mem::offset_of!(IDXGISwapChain_Vtbl, Present));
const RESIZE: usize = place(std::mem::offset_of!(IDXGISwapChain_Vtbl, ResizeBuffers));
const PRESENT1: usize = place(std::mem::offset_of!(IDXGISwapChain1_Vtbl, Present1));
const RESIZE1: usize = place(std::mem::offset_of!(IDXGISwapChain3_Vtbl, ResizeBuffers1));
const PLACES: [usize; 4] = [PRESENT, RESIZE, PRESENT1, RESIZE1];

type Present = unsafe extern "system" fn(*mut c_void, u32, DXGI_PRESENT) -> HRESULT;
type Present1 = unsafe extern "system" fn(
    *mut c_void,
    u32,
    DXGI_PRESENT,
    *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT;
type Resize = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    DXGI_FORMAT,
    DXGI_SWAP_CHAIN_FLAG,
) -> HRESULT;
type Resize1 = unsafe extern "system" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    DXGI_FORMAT,
    DXGI_SWAP_CHAIN_FLAG,
    *const u32,
    *const *mut c_void,
) -> HRESULT;

/// Windows' own functions, in the order of [`PLACES`].
static OWN: [AtomicPtr<c_void>; 4] = [const { AtomicPtr::new(std::ptr::null_mut()) }; 4];
/// How many calls are in one of ours now.
static INSIDE: AtomicUsize = AtomicUsize::new(0);

/// Counted while a call is in one of our functions.
struct Inside;

impl Inside {
    fn new() -> Self {
        INSIDE.fetch_add(1, SeqCst);
        Self
    }
}

impl Drop for Inside {
    fn drop(&mut self) {
        INSIDE.fetch_sub(1, SeqCst);
    }
}

pub fn nobody_inside() -> bool {
    INSIDE.load(SeqCst) == 0
}

unsafe extern "system" fn present(chain: *mut c_void, sync: u32, flags: DXGI_PRESENT) -> HRESULT {
    let _inside = Inside::new();
    if flags.0 & DXGI_PRESENT_TEST.0 == 0 {
        copy::picture(chain);
    }
    // SAFETY: Windows' own function, kept before ours was put in, with the
    // game's own arguments.
    unsafe {
        let own: Present = std::mem::transmute(OWN[0].load(SeqCst));
        own(chain, sync, flags)
    }
}

unsafe extern "system" fn present1(
    chain: *mut c_void,
    sync: u32,
    flags: DXGI_PRESENT,
    parameters: *const DXGI_PRESENT_PARAMETERS,
) -> HRESULT {
    let _inside = Inside::new();
    if flags.0 & DXGI_PRESENT_TEST.0 == 0 {
        copy::picture(chain);
    }
    // SAFETY: as in `present`.
    unsafe {
        let own: Present1 = std::mem::transmute(OWN[2].load(SeqCst));
        own(chain, sync, flags, parameters)
    }
}

unsafe extern "system" fn resize(
    chain: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: DXGI_SWAP_CHAIN_FLAG,
) -> HRESULT {
    let _inside = Inside::new();
    copy::rest(chain);
    // SAFETY: as in `present`.
    unsafe {
        let own: Resize = std::mem::transmute(OWN[1].load(SeqCst));
        own(chain, count, width, height, format, flags)
    }
}

#[allow(clippy::too_many_arguments)] // Windows' own function has them.
unsafe extern "system" fn resize1(
    chain: *mut c_void,
    count: u32,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags: DXGI_SWAP_CHAIN_FLAG,
    nodes: *const u32,
    queues: *const *mut c_void,
) -> HRESULT {
    let _inside = Inside::new();
    copy::rest(chain);
    // SAFETY: as in `present`.
    unsafe {
        let own: Resize1 = std::mem::transmute(OWN[3].load(SeqCst));
        own(chain, count, width, height, format, flags, nodes, queues)
    }
}

fn ours() -> [*mut c_void; 4] {
    [
        present as Present as *mut c_void,
        resize as Resize as *mut c_void,
        present1 as Present1 as *mut c_void,
        resize1 as Resize1 as *mut c_void,
    ]
}

/// A window nobody sees, for a swap chain of our own.
pub struct Unseen(pub HWND);

impl Unseen {
    pub fn new() -> Result<Self> {
        // SAFETY: a window of Windows' own class, destroyed in `drop` on
        // this same thread.
        unsafe {
            let none = WINDOW_EX_STYLE(0);
            let hwnd = CreateWindowExW(
                none,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                8,
                8,
                None,
                None,
                None,
                None,
            )?;
            Ok(Self(hwnd))
        }
    }
}

impl Drop for Unseen {
    fn drop(&mut self) {
        // SAFETY: made in `new`.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// A swap chain as any other, to find the table by.
fn chain(window: HWND) -> Result<IDXGISwapChain3> {
    let desc = DXGI_SWAP_CHAIN_DESC {
        BufferDesc: DXGI_MODE_DESC {
            Width: 8,
            Height: 8,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            ..Default::default()
        },
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        OutputWindow: window,
        Windowed: true.into(),
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        Flags: 0,
    };
    // The processor's renderer first: it costs the graphics card nothing.
    let mut last = E_FAIL.into();
    for kind in [D3D_DRIVER_TYPE_WARP, D3D_DRIVER_TYPE_HARDWARE] {
        let mut chain = None;
        // SAFETY: a valid description and out slot.
        let made = unsafe {
            D3D11CreateDeviceAndSwapChain(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_FLAG(0),
                None,
                D3D11_SDK_VERSION,
                Some(&raw const desc),
                Some(&raw mut chain),
                None,
                None,
                None,
            )
        };
        match (made, chain) {
            (Ok(()), Some(chain)) => return chain.cast(),
            (Err(e), _) => last = e,
            _ => {}
        }
    }
    Err(last)
}

/// From where to where `dxgi.dll` lies in memory.
fn dxgi() -> Result<std::ops::Range<usize>> {
    let mut info = MODULEINFO::default();
    // SAFETY: a module that is loaded (this library needs it), a valid slot
    // of the size given.
    unsafe {
        let module = GetModuleHandleW(w!("dxgi.dll"))?;
        let size = size_of::<MODULEINFO>() as u32;
        K32GetModuleInformation(GetCurrentProcess(), module, &raw mut info, size).ok()?;
    }
    let from = info.lpBaseOfDll as usize;
    Ok(from..from + info.SizeOfImage as usize)
}

/// The table every swap chain uses.
pub struct Table(*mut *mut c_void);

impl Table {
    pub fn find() -> std::result::Result<Self, Why> {
        let window = Unseen::new().map_err(|_| Why::Failed)?;
        let chain = chain(window.0).map_err(|_| Why::Failed)?;
        let dxgi = dxgi().map_err(|_| Why::Failed)?;
        // SAFETY: a COM object begins with the address of its table.
        let table = unsafe { *chain.as_raw().cast::<*mut *mut c_void>() };
        let end = table as usize + size_of::<IDXGISwapChain3_Vtbl>();
        if !dxgi.contains(&(table as usize)) || !dxgi.contains(&end) {
            return Err(Why::Foreign);
        }
        // The older names of the same object must lead to the same table.
        let first: IDXGISwapChain = chain.cast().map_err(|_| Why::Failed)?;
        let second: IDXGISwapChain1 = chain.cast().map_err(|_| Why::Failed)?;
        // SAFETY: as above.
        let same = |raw: *mut c_void| unsafe { *raw.cast::<*mut *mut c_void>() } == table;
        if !same(first.as_raw()) || !same(second.as_raw()) {
            return Err(Why::Foreign);
        }
        let whole = PLACES.iter().all(|&i| {
            // SAFETY: within the table, which is in `dxgi.dll`.
            let entry = unsafe { table.add(i).read_volatile() };
            dxgi.contains(&(entry as usize))
        });
        if whole {
            Ok(Self(table))
        } else {
            Err(Why::Foreign)
        }
    }

    /// Puts ours in.
    pub fn put(self) -> std::result::Result<Put, Why> {
        for (own, &i) in OWN.iter().zip(&PLACES) {
            // SAFETY: within the table.
            own.store(unsafe { self.0.add(i).read_volatile() }, SeqCst);
        }
        let mut put = Put {
            table: self.0,
            of: 0,
        };
        for new in ours() {
            let old = OWN[put.of].load(SeqCst);
            if !put.change(PLACES[put.of], old, new) {
                // All of them or none.
                put.back();
                return Err(Why::Failed);
            }
            put.of += 1;
        }
        Ok(put)
    }
}

/// Ours are in the table.
pub struct Put {
    table: *mut *mut c_void,
    /// How many of them.
    of: usize,
}

impl Put {
    /// Changes entry `i` from `old` to `new`. False when it was not `old`,
    /// or Windows did not let it be written.
    fn change(&self, i: usize, old: *mut c_void, new: *mut c_void) -> bool {
        // SAFETY: an entry of the table: one word, written at once while
        // others may read it, and its page is as before afterwards.
        unsafe {
            let entry = self.table.add(i);
            let mut was = PAGE_PROTECTION_FLAGS(0);
            let word = size_of::<usize>();
            if VirtualProtect(entry.cast(), word, PAGE_READWRITE, &raw mut was).is_err() {
                return false;
            }
            let done = AtomicPtr::from_ptr(entry).compare_exchange(old, new, SeqCst, SeqCst);
            let _ = VirtualProtect(entry.cast(), word, was, &raw mut was);
            done.is_ok()
        }
    }

    /// Puts Windows' own back. False when another program put its own over
    /// ours since: it calls ours, so the library must stay (and does
    /// nothing but pass on).
    pub fn back(&self) -> bool {
        let mut all = true;
        for (k, new) in ours().into_iter().enumerate().take(self.of) {
            all &= self.change(PLACES[k], new, OWN[k].load(SeqCst));
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_functions_are_where_windows_has_them() {
        // `IUnknown` has three, `IDXGIObject` four, the device's child one.
        assert_eq!(PLACES, [8, 13, 22, 39]);
    }
}
