//! What Windows calls: the hook VANTA sets on the taskbar's thread starts
//! XAML diagnostics with this library as its tool; Windows then asks for
//! the tool (COM), and hands it the diagnostics site of each XAML thread.
use crate::effect::{apply_accent, apply_chosen, see_through, style};
use crate::tree::{load_rules, report_unmatched, restyle_all, Engine, Watcher, ENGINES, STARTED};
use crate::util::{log, wide};
use crate::xaml::{IVisualTreeService, IVisualTreeServiceCallback2, IXamlDiagnostics};
use crate::{CLSID_TAP, STYLE_EVENT};
use std::ffi::c_void;
use windows::core::{implement, Interface, Ref, BOOL, GUID, HRESULT, PCWSTR};
use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_NOTIMPL, E_POINTER, HINSTANCE, LPARAM,
    S_FALSE, WAIT_TIMEOUT,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::Win32::System::LibraryLoader::GetProcAddress;
use windows::Win32::System::Ole::{IObjectWithSite, IObjectWithSite_Impl};
use windows::Win32::System::Threading::CreateEventW;
use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjects, QS_ALLINPUT};

/// What Windows loads: the tool that gets the diagnostics site.
#[implement(IObjectWithSite)]
struct Tap;

impl IObjectWithSite_Impl for Tap_Impl {
    fn SetSite(&self, site: Ref<'_, windows::core::IUnknown>) -> windows::core::Result<()> {
        let Some(site) = site.as_ref() else {
            return Ok(());
        };
        // SAFETY: no arguments.
        let tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        log(&format!("engine: site given on os thread {tid}"));
        let vts: IVisualTreeService = match site.cast() {
            Ok(v) => v,
            Err(e) => {
                log(&format!("engine: no visual tree service ({e})"));
                return Err(e);
            }
        };
        let idx = {
            let mut all = ENGINES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if all.iter().any(|e| e.vts.as_raw() == vts.as_raw()) {
                // This thread is already watched.
                return Ok(());
            }
            let diag = match site.cast::<IXamlDiagnostics>() {
                Ok(d) => Some(d),
                Err(e) => {
                    log(&format!("engine: no diagnostics interface ({e})"));
                    None
                }
            };
            all.push(Engine::new(vts.clone(), diag));
            all.len() - 1
        };
        // (Walking down from the roots when the engine arrives late hung
        // the taskbar's thread in VisualTreeHelper on 26H2: not done; the
        // second callback interface has Windows send the whole tree.)
        // Advising from the XAML thread itself would deadlock.
        struct SendVts(IVisualTreeService);
        // SAFETY: free-threaded, see `Engine`.
        unsafe impl Send for SendVts {}
        let v = SendVts(vts);
        // (A thread that can't be made is no reason to take Explorer down.)
        let _ = std::thread::Builder::new().spawn(move || {
            let v = v;
            load_rules();
            let cb: IVisualTreeServiceCallback2 = Watcher { idx }.into();
            // SAFETY: a live service and our callback (it holds its
            // own reference).
            let hr = unsafe { v.0.AdviseVisualTreeChange(cb.as_raw()) };
            log(&format!("engine: advise 0x{:08x}", hr.0));
            std::mem::forget(cb);
            // One thread answers VANTA for every XAML thread.
            if STARTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
                return;
            }
            // Outside the taskbar's Explorer VANTA's signal can't be
            // heard (an app container) or isn't this process's to take (an
            // Explorer of folder windows only): the rules are looked at a
            // few times a second instead.
            if crate::util::home() != crate::util::Home::Explorer {
                let mut read = crate::util::rules_text();
                loop {
                    // Asleep until VANTA's key in the registry changes
                    // (where that cannot be waited on: a look now and then).
                    if !crate::util::wait_for_rules_change(|| crate::util::rules_text() != read) {
                        std::thread::sleep(std::time::Duration::from_millis(1000));
                    }
                    let now = crate::util::rules_text();
                    if now != read {
                        read = now;
                        let _ = std::panic::catch_unwind(restyle_all);
                    }
                }
            }
            // Then: read the look again whenever VANTA asks.
            let name = wide(STYLE_EVENT);
            // SAFETY: a named auto-reset event of our own.
            let Ok(ev) = (unsafe { CreateEventW(None, false, false, PCWSTR(name.as_ptr())) })
            else {
                return;
            };
            // Explorer puts its own window effect back now and then (Start
            // opening, another window in front, a theme change): the
            // effect is laid again when one of those happens (`wake`), and
            // a few more times just after, since Explorer's own comes a
            // moment later. Between them the thread sleeps: nothing is
            // looked at on a timer.
            // With Windows' own taskbar look there is nothing to lay again
            // and nothing is listened to: the thread sleeps until VANTA
            // asks, after a few quick looks that follow each change (what
            // the rules did not match is reported once the taskbar has
            // settled).
            let mut quick = 8u32;
            let mut echoes = 0u32;
            let mut chosen = style();
            let mut ears: Option<crate::wake::Ears> = None;
            loop {
                let lay_again = see_through(&chosen);
                if lay_again && ears.is_none() {
                    ears = Some(crate::wake::Ears::open());
                } else if !lay_again {
                    ears = None;
                }
                let wait = if quick > 0 || echoes > 0 {
                    250
                } else {
                    u32::MAX
                };
                // SAFETY: our event handle; messages wake the wait too.
                let r = unsafe { MsgWaitForMultipleObjects(Some(&[ev]), false, wait, QS_ALLINPUT) };
                if r == WAIT_TIMEOUT {
                    if quick > 0 {
                        quick -= 1;
                        let _ = std::panic::catch_unwind(report_unmatched);
                        // While the taskbar settles after a change, the
                        // effect is laid with each look, as it always was.
                        if lay_again {
                            apply_accent(&chosen);
                        }
                    } else if echoes > 0 {
                        echoes -= 1;
                        if lay_again {
                            apply_accent(&chosen);
                        }
                    }
                    continue;
                }
                if r.0 == 1 {
                    // Messages: the events come in with them.
                    crate::wake::take_messages();
                    if crate::wake::heard() && lay_again {
                        apply_accent(&chosen);
                        echoes = crate::wake::ECHOES;
                    }
                    continue;
                }
                if r.0 != 0 {
                    break;
                }
                quick = 8;
                chosen = style();
                let _ = std::panic::catch_unwind(apply_chosen);
                let _ = std::panic::catch_unwind(restyle_all);
            }
        });
        Ok(())
    }

    fn GetSite(&self, _riid: *const GUID, ppv: *mut *mut c_void) -> windows::core::Result<()> {
        if !ppv.is_null() {
            // SAFETY: the caller's out pointer.
            unsafe { *ppv = std::ptr::null_mut() };
        }
        Err(E_NOTIMPL.into())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<'_, windows::core::IUnknown>,
        riid: *const GUID,
        ppv: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        if ppv.is_null() || riid.is_null() {
            return Err(E_POINTER.into());
        }
        let tap: IObjectWithSite = Tap.into();
        // SAFETY: the caller's out pointer and interface id.
        unsafe { tap.query(riid, ppv).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> windows::core::Result<()> {
        Ok(())
    }
}

/// COM's entry: the factory for our tool.
///
/// # Safety
/// COM calls it with valid or null pointers, which are checked.
#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if clsid.is_null() || riid.is_null() || ppv.is_null() {
        return E_POINTER;
    }
    // SAFETY: checked non-null above.
    if unsafe { *clsid } != GUID::from_u128(CLSID_TAP) {
        return CLASS_E_CLASSNOTAVAILABLE;
    }
    let f: IClassFactory = Factory.into();
    // SAFETY: the caller's out pointer and interface id.
    unsafe { f.query(riid, ppv) }
}

type InitXamlDiag = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, GUID, PCWSTR) -> HRESULT;

/// Starts XAML diagnostics with this library as the tool, from the
/// thread that calls it (the taskbar's own, through the hook below).
/// False when the thread has no XAML yet (asked again later).
/// Explorer has one XAML diagnostics core: started once, from any thread.
static DIAG_STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// One engine per Explorer. After an update the library has a new file
/// name, so Windows would load it beside the one already running there and
/// both would style the taskbar. The first to arrive takes a name in this
/// process; a later copy sees it taken and stays out until Explorer starts
/// again.
fn first_engine_here() -> bool {
    static FIRST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FIRST.get_or_init(|| {
        use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
        use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
        // SAFETY: no arguments.
        let pid = unsafe { GetCurrentProcessId() };
        let name = wide(&format!("Local\\VantaShellEngine.{pid}"));
        // SAFETY: a NUL-terminated name alive for the call. The handle is
        // kept for the life of the process: that is what holds the name.
        let made = unsafe { CreateMutexW(None, false, PCWSTR(name.as_ptr())) };
        // SAFETY: read right after the call it reports on.
        let taken = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let first = made.is_ok() && !taken;
        if !first {
            log("hook: another engine already runs in this Explorer; this one stays out");
        }
        first
    })
}

fn start_here() -> bool {
    if DIAG_STARTED.load(std::sync::atomic::Ordering::Acquire) {
        return true;
    }
    if !first_engine_here() {
        return true;
    }
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, LoadLibraryW,
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN,
    };
    use windows::Win32::System::Threading::GetCurrentProcessId;
    // SAFETY: our own module, found from an address inside it and kept
    // loaded for good (Explorer holds the engine from now on); the
    // export looked up by name and only called if present.
    unsafe {
        let mut me = windows::Win32::Foundation::HMODULE::default();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(start_here as *const () as *const u16),
            &mut me,
        )
        .is_err()
        {
            log("hook: can't pin");
            return true;
        }
        let mut path = [0u16; 1024];
        let n = GetModuleFileNameW(Some(me), &mut path) as usize;
        if n == 0 {
            return true;
        }
        let path: Vec<u16> = path[..n].iter().copied().chain(Some(0)).collect();
        let lib = wide("Windows.UI.Xaml.dll");
        let Ok(m) = LoadLibraryW(PCWSTR(lib.as_ptr())) else {
            log("hook: no Windows.UI.Xaml.dll");
            return true;
        };
        let Some(f) = GetProcAddress(m, windows::core::s!("InitializeXamlDiagnosticsEx")) else {
            log("hook: no diagnostics export");
            return true;
        };
        let init: InitXamlDiag = std::mem::transmute(f);
        for k in 1..=20 {
            let name = wide(&format!("VisualDiagConnection{k}"));
            let empty = wide("");
            let r = init(
                PCWSTR(name.as_ptr()),
                GetCurrentProcessId(),
                PCWSTR(empty.as_ptr()),
                PCWSTR(path.as_ptr()),
                GUID::from_u128(CLSID_TAP),
                PCWSTR::null(),
            );
            log(&format!(
                "hook: start {k} on os thread {}: 0x{:08x}",
                windows::Win32::System::Threading::GetCurrentThreadId(),
                r.0
            ));
            // ERROR_NOT_FOUND on the first name: this thread has no
            // XAML (yet). Every other name may reach another XAML core
            // of Explorer: all are tried.
            if r.0 as u32 == 0x8007_0490 {
                if k == 1 {
                    return false;
                }
                break;
            }
            if r.is_ok() {
                DIAG_STARTED.store(true, std::sync::atomic::Ordering::Release);
            }
        }
        true
    }
}

/// The newer XAML (WinUI 3) that File Explorer's windows are drawn with,
/// if this process has it loaded: the library of the Windows App Runtime
/// that has its diagnostics' way in.
fn winui_library() -> Option<windows::Win32::Foundation::HMODULE> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, MODULEENTRY32W, TH32CS_SNAPMODULE,
    };
    // SAFETY: a snapshot of this process's own modules, walked and closed
    // here.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE, 0).ok()?;
        let mut entry = MODULEENTRY32W {
            dwSize: std::mem::size_of::<MODULEENTRY32W>() as u32,
            ..Default::default()
        };
        let mut found = None;
        if Module32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExePath
                    .iter()
                    .position(|c| *c == 0)
                    .unwrap_or(entry.szExePath.len());
                let path = String::from_utf16_lossy(&entry.szExePath[..len]).to_lowercase();
                if path.ends_with("\\microsoft.internal.frameworkudk.dll")
                    && path.contains("windowsappruntime")
                {
                    found = Some(entry.hModule);
                    break;
                }
                if Module32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
        found
    }
}

/// Starts the newer XAML's diagnostics from this thread, with this library
/// as the tool: a File Explorer window's own thread, through the hook.
fn start_winui_here() {
    thread_local! {
        static TRIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    static NAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    if TRIED.with(std::cell::Cell::get) || !first_engine_here() {
        return;
    }
    let Some(lib) = winui_library() else {
        return;
    };
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
        GET_MODULE_HANDLE_EX_FLAG_PIN,
    };
    use windows::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
    // SAFETY: as in `start_here`: our own module pinned and named, the
    // export looked up by name and only called if present.
    unsafe {
        let mut me = windows::Win32::Foundation::HMODULE::default();
        if GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
            PCWSTR(start_winui_here as *const () as *const u16),
            &mut me,
        )
        .is_err()
        {
            return;
        }
        let mut path = [0u16; 1024];
        let n = GetModuleFileNameW(Some(me), &mut path) as usize;
        if n == 0 {
            return;
        }
        let path: Vec<u16> = path[..n].iter().copied().chain(Some(0)).collect();
        let Some(f) = GetProcAddress(lib, windows::core::s!("InitializeXamlDiagnosticsEx")) else {
            log("hook: the newer XAML has no diagnostics export");
            TRIED.with(|t| t.set(true));
            return;
        };
        let init: InitXamlDiag = std::mem::transmute(f);
        let k = NAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let name = wide(&format!("WinUIVisualDiagConnection{k}"));
        let empty = wide("");
        let r = init(
            PCWSTR(name.as_ptr()),
            GetCurrentProcessId(),
            PCWSTR(empty.as_ptr()),
            PCWSTR(path.as_ptr()),
            GUID::from_u128(CLSID_TAP),
            PCWSTR::null(),
        );
        log(&format!(
            "hook: newer XAML start {k} on os thread {}: 0x{:08x}",
            GetCurrentThreadId(),
            r.0
        ));
        // ERROR_NOT_FOUND: this thread has none of it (asked again when
        // the hook comes back to it).
        if r.0 as u32 != 0x8007_0490 {
            TRIED.with(|t| t.set(true));
        }
    }
}

/// The hook VANTA sets on the taskbar's thread: on VANTA's message it
/// starts the engine there, once.
///
/// # Safety
/// Called by Windows as a WH_CALLWNDPROC hook.
#[no_mangle]
pub unsafe extern "system" fn VantaCallWndHook(
    code: i32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, RegisterWindowMessageW, CWPSTRUCT,
    };
    thread_local! {
        static DONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }
    if code >= 0 && lparam.0 != 0 {
        // SAFETY: for WH_CALLWNDPROC, lparam points at a CWPSTRUCT.
        let msg = unsafe { (*(lparam.0 as *const CWPSTRUCT)).message };
        // Asked of Windows once: the hook sees every message of the thread
        // while it is set.
        static OURS: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let ours = *OURS.get_or_init(|| {
            let name = wide(super::LOAD_MESSAGE);
            // SAFETY: a NUL-terminated name.
            unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) }
        });
        if msg == ours {
            if !DONE.with(std::cell::Cell::get) {
                let started = std::panic::catch_unwind(start_here).unwrap_or(true);
                DONE.with(|d| d.set(started));
            }
            if matches!(
                crate::util::home(),
                crate::util::Home::Explorer | crate::util::Home::Files
            ) {
                let _ = std::panic::catch_unwind(start_winui_here);
            }
        }
    }
    // SAFETY: passes the call on, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Kept loaded: Explorer may ask again at any time.
#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

#[no_mangle]
pub extern "system" fn DllMain(_: HINSTANCE, _: u32, _: *mut c_void) -> BOOL {
    true.into()
}
