//! `vanta-fps`: the Windows service that measures frame rates.
//!
//! It starts a real-time ETW session (which needs LocalSystem or an
//! administrator), enables the DXGI and Direct3D 9 runtime providers and
//! counts their `Present` events per process. Four times a second it
//! publishes the rates in the shared memory block described in the library.
//! Nothing is injected into any program, so anti-cheat systems are not
//! involved.
//!
//! `vanta-fps --console` runs the same loop in a console (elevated), and
//! prints what it measures, for testing; `--for <seconds>` ends it on its
//! own.
#![allow(unsafe_code)]
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--console") {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let limit = args
            .iter()
            .position(|a| a == "--for")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u64>().ok());
        if let Some(secs) = limit {
            let stop = std::sync::Arc::clone(&stop);
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(secs));
                etw::request_stop(&stop);
            });
        }
        if let Err(e) = etw::run(&stop, true) {
            eprintln!("vanta-fps: {e}");
            std::process::exit(1);
        }
        return;
    }
    service::dispatch();
}

#[cfg(windows)]
mod etw {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use windows::core::{GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{
        CloseHandle, LocalFree, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, HANDLE, HLOCAL, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::Win32::System::Diagnostics::Etw::{
        CloseTrace, ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, StartTraceW,
        CONTROLTRACE_HANDLE, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD,
        EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
        EVENT_TRACE_REAL_TIME_MODE, PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD,
        PROCESS_TRACE_MODE_REAL_TIME, TRACE_LEVEL_INFORMATION, WNODE_FLAG_TRACED_GUID,
    };
    use windows::Win32::System::Memory::{
        CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, PAGE_READWRITE,
    };
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
    };

    use tzt_fps::stats::FrameLog;
    use tzt_fps::{Block, MAPPING_NAME, MAX_APPS};

    const SESSION: &str = "VANTA-FPS";

    /// Microsoft-Windows-DXGI.
    const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
    /// Microsoft-Windows-D3D9.
    const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
    /// DXGI `Present_Start` and `PresentMultiplaneOverlay_Start`.
    const DXGI_PRESENT: [u16; 2] = [42, 55];
    /// D3D9 `Present_Start`.
    const D3D9_PRESENT: u16 = 1;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn log() -> &'static Mutex<FrameLog> {
        static LOG: OnceLock<Mutex<FrameLog>> = OnceLock::new();
        LOG.get_or_init(Mutex::default)
    }

    /// Event timestamps are FILETIME (100 ns); frames are kept in ms.
    fn filetime_ms(t: i64) -> f64 {
        t as f64 / 10_000.0
    }

    unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
        // SAFETY: ETW passes a valid record for the duration of the call.
        let Some(record) = (unsafe { record.as_ref() }) else {
            return;
        };
        let header = &record.EventHeader;
        let id = header.EventDescriptor.Id;
        let present = (header.ProviderId == DXGI && DXGI_PRESENT.contains(&id))
            || (header.ProviderId == D3D9 && id == D3D9_PRESENT);
        if !present {
            return;
        }
        if let Ok(mut log) = log().lock() {
            log.frame(header.ProcessId, filetime_ms(header.TimeStamp));
        }
    }

    /// `EVENT_TRACE_PROPERTIES` followed by room for the session name.
    struct Properties {
        buf: Vec<u64>,
    }

    impl Properties {
        fn new() -> Self {
            let size = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() + 2 * 1024;
            let mut buf = vec![0u64; size.div_ceil(8)];
            // SAFETY: `buf` is zeroed, 8-byte aligned and larger than the
            // struct, so it may be written as one.
            let p = unsafe { &mut *buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
            p.Wnode.BufferSize = size as u32;
            p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
            // The QPC clock; the consumer gets it as system time (FILETIME).
            p.Wnode.ClientContext = 1;
            p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
            p.FlushTimer = 1;
            p.LoggerNameOffset = std::mem::size_of::<EVENT_TRACE_PROPERTIES>() as u32;
            Self { buf }
        }

        fn as_mut(&mut self) -> *mut EVENT_TRACE_PROPERTIES {
            self.buf.as_mut_ptr().cast()
        }
    }

    fn stop_session() {
        let name = wide(SESSION);
        let mut props = Properties::new();
        // SAFETY: `props` is a properly sized buffer and `name` NUL-terminated.
        let _ = unsafe {
            ControlTraceW(
                CONTROLTRACE_HANDLE::default(),
                PCWSTR(name.as_ptr()),
                props.as_mut(),
                EVENT_TRACE_CONTROL_STOP,
            )
        };
    }

    /// The shared memory block, readable by every signed-in user.
    struct Shared {
        handle: HANDLE,
        view: *mut Block,
    }

    impl Shared {
        fn create() -> Result<Self, String> {
            // SYSTEM full access, authenticated users read.
            let sddl = wide("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;GR;;;AU)");
            let mut sd = PSECURITY_DESCRIPTOR::default();
            // SAFETY: `sddl` is NUL-terminated; `sd` receives a LocalAlloc'd
            // descriptor freed below.
            unsafe {
                ConvertStringSecurityDescriptorToSecurityDescriptorW(
                    PCWSTR(sddl.as_ptr()),
                    SDDL_REVISION_1,
                    &mut sd,
                    None,
                )
            }
            .map_err(|e| format!("security descriptor: {e}"))?;
            let sa = SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: false.into(),
            };
            let name = wide(MAPPING_NAME);
            let size = std::mem::size_of::<Block>() as u32;
            // SAFETY: a pagefile-backed mapping of `size` bytes; `sa` and
            // `name` outlive the call.
            let handle = unsafe {
                CreateFileMappingW(
                    HANDLE(-1isize as *mut core::ffi::c_void),
                    Some(&sa),
                    PAGE_READWRITE,
                    0,
                    size,
                    PCWSTR(name.as_ptr()),
                )
            };
            // SAFETY: freeing the descriptor allocated above, once.
            unsafe {
                let _ = LocalFree(Some(HLOCAL(sd.0)));
            }
            let handle = handle.map_err(|e| format!("shared memory: {e}"))?;
            let _ = ERROR_ALREADY_EXISTS; // reusing a block left behind is fine
                                          // SAFETY: `handle` is the mapping just created, `size` bytes.
            let view = unsafe { MapViewOfFile(handle, FILE_MAP_ALL_ACCESS, 0, 0, size as usize) };
            if view.Value.is_null() {
                // SAFETY: closing the handle created above, once.
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return Err("shared memory: map failed".into());
            }
            let view = view.Value.cast::<Block>();
            // SAFETY: the view is `size` bytes, writable, and only this
            // process writes it.
            unsafe { std::ptr::write_volatile(view, Block::default()) };
            Ok(Self { handle, view })
        }

        fn publish(&mut self, apps: &[tzt_fps::AppFrames], now: u64) {
            // SAFETY: `view` is the mapped block (see `create`). `seq` goes
            // odd while writing and even after, so a reader can tell a torn
            // copy (see `Reader::read`).
            unsafe {
                let seq_ptr = std::ptr::addr_of_mut!((*self.view).seq);
                let seq = std::ptr::read_volatile(seq_ptr);
                std::ptr::write_volatile(seq_ptr, seq.wrapping_add(1));
                std::sync::atomic::fence(Ordering::Release);
                let mut block = Block {
                    seq: seq.wrapping_add(1),
                    written_ms: now,
                    count: apps.len().min(MAX_APPS) as u32,
                    ..Block::default()
                };
                for (slot, app) in block.apps.iter_mut().zip(apps) {
                    *slot = *app;
                }
                std::ptr::write_volatile(self.view, block);
                std::sync::atomic::fence(Ordering::Release);
                std::ptr::write_volatile(seq_ptr, seq.wrapping_add(2));
            }
        }
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            // SAFETY: unmapping and closing what `create` made, once each.
            unsafe {
                let _ =
                    UnmapViewOfFile(windows::Win32::System::Memory::MEMORY_MAPPED_VIEW_ADDRESS {
                        Value: self.view.cast(),
                    });
                let _ = CloseHandle(self.handle);
            }
        }
    }

    /// Set with `stop`, so a service at rest sleeps until it is wanted or
    /// told to end, and never wakes just to look.
    fn stop_event() -> Option<HANDLE> {
        static EVENT: OnceLock<usize> = OnceLock::new();
        let raw = *EVENT.get_or_init(|| {
            // SAFETY: an unnamed manual-reset event, kept for the life of
            // the process.
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
                .map_or(0, |h| h.0 as usize)
        });
        (raw != 0).then_some(HANDLE(raw as *mut core::ffi::c_void))
    }

    /// Asks [`run`] to end.
    pub fn request_stop(stop: &AtomicBool) {
        stop.store(true, Ordering::Relaxed);
        if let Some(event) = stop_event() {
            // SAFETY: the event made above.
            let _ = unsafe { SetEvent(event) };
        }
    }

    /// Runs until `stop` is set. `print` writes each second's rates to the
    /// console.
    pub fn run(stop: &Arc<AtomicBool>, print: bool) -> Result<(), String> {
        let mut shared = Shared::create()?;
        let wanted = wanted_event()?;
        // SAFETY: the event created above, for each wait and at the end.
        let asked = |wait_ms: u32| unsafe { WaitForSingleObject(wanted, wait_ms) == WAIT_OBJECT_0 };
        let ending = stop_event();
        let mut result = Ok(());
        while !stop.load(Ordering::Relaxed) {
            // At rest: nothing is traced, and the thread sleeps until a
            // reader says it wants frame rates or the service is told to end.
            let is_wanted = match ending {
                // SAFETY: two live events of this process.
                Some(ending) => unsafe {
                    WaitForMultipleObjects(&[wanted, ending], false, INFINITE) == WAIT_OBJECT_0
                },
                None => asked(2_000),
            };
            if !is_wanted {
                continue;
            }
            result = measure(stop, print, &mut shared, &asked);
            if result.is_err() {
                break;
            }
            // Nobody reads any more: the block says so by going stale, and
            // the frames seen are forgotten.
            if let Ok(mut log) = log().lock() {
                *log = FrameLog::default();
            }
        }
        // SAFETY: closing the event created above, once.
        unsafe {
            let _ = CloseHandle(wanted);
        }
        result
    }

    /// The event readers set while they want frame rates: any signed-in
    /// user may set it, nothing more.
    fn wanted_event() -> Result<HANDLE, String> {
        let sddl = wide("D:(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x100002;;;AU)");
        let mut sd = PSECURITY_DESCRIPTOR::default();
        // SAFETY: `sddl` is NUL-terminated; `sd` receives an allocation
        // freed below.
        unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .map_err(|e| format!("security descriptor: {e}"))?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd.0,
            bInheritHandle: false.into(),
        };
        let name = wide(tzt_fps::WANTED_NAME);
        // SAFETY: an auto-reset event, not set; `sa` and `name` outlive
        // the call.
        let event = unsafe { CreateEventW(Some(&sa), false, false, PCWSTR(name.as_ptr())) };
        // SAFETY: freeing the descriptor allocated above, once.
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
        event.map_err(|e| format!("the readers' event: {e}"))
    }

    /// Traces and publishes for as long as readers keep asking, or until
    /// `stop`.
    fn measure(
        stop: &Arc<AtomicBool>,
        print: bool,
        shared: &mut Shared,
        asked: &dyn Fn(u32) -> bool,
    ) -> Result<(), String> {
        // A session left over from a crash keeps its name; stop it first.
        stop_session();
        let name = wide(SESSION);
        let mut props = Properties::new();
        let mut session = CONTROLTRACE_HANDLE::default();
        // SAFETY: `props` is a properly sized buffer, `name` NUL-terminated.
        let err = unsafe { StartTraceW(&mut session, PCWSTR(name.as_ptr()), props.as_mut()) };
        if err != ERROR_SUCCESS {
            return Err(format!(
                "could not start the ETW session ({}) — it needs to run as a service or elevated",
                err.0
            ));
        }
        for provider in [DXGI, D3D9] {
            // SAFETY: `session` was just started; the GUID outlives the call.
            let err = unsafe {
                EnableTraceEx2(
                    session,
                    &provider,
                    EVENT_CONTROL_CODE_ENABLE_PROVIDER.0,
                    TRACE_LEVEL_INFORMATION as u8,
                    0,
                    0,
                    0,
                    None,
                )
            };
            if err != ERROR_SUCCESS {
                stop_session();
                return Err(format!("could not enable a provider ({})", err.0));
            }
        }

        let mut logger_name = wide(SESSION);
        let mut logfile = EVENT_TRACE_LOGFILEW {
            LoggerName: PWSTR(logger_name.as_mut_ptr()),
            ..Default::default()
        };
        logfile.Anonymous1.ProcessTraceMode =
            PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        logfile.Anonymous2.EventRecordCallback = Some(on_event);
        // SAFETY: `logfile` names the running session and points at a
        // callback with the right signature.
        let trace = unsafe { OpenTraceW(&mut logfile) };
        if trace.Value == u64::MAX {
            stop_session();
            return Err("could not open the ETW session".into());
        }
        let consumer = std::thread::Builder::new()
            .name("etw".into())
            .spawn(move || {
                let handles = [PROCESSTRACE_HANDLE { Value: trace.Value }];
                // SAFETY: blocks delivering events until the session stops.
                let _ = unsafe { ProcessTrace(&handles, None, None) };
            });
        let consumer = match consumer {
            Ok(c) => c,
            Err(e) => {
                // Nothing would read the session: it is not left running.
                stop_session();
                // SAFETY: closing the consumer handle opened above, once.
                unsafe {
                    let _ = CloseTrace(PROCESSTRACE_HANDLE { Value: trace.Value });
                }
                return Err(e.to_string());
            }
        };

        // Event times are system time; the block uses GetTickCount64. The
        // offset between the two is taken once per publish.
        let mut printed = 0u64;
        // SAFETY: no arguments.
        let mut asked_at = unsafe { GetTickCount64() };
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            // SAFETY: no arguments.
            let tick = unsafe { GetTickCount64() };
            if asked(0) {
                asked_at = tick;
            } else if tick.saturating_sub(asked_at) > tzt_fps::WANTED_FOR_MS {
                break;
            }
            let now_ft = now_filetime_ms();
            let offset = tick as f64 - now_ft;
            let apps = match log().lock() {
                Ok(mut log) => log.snapshot(now_ft, |t| (t + offset).max(0.0) as u64),
                Err(_) => Vec::new(),
            };
            shared.publish(&apps, tick);
            if print && tick - printed >= 1_000 {
                printed = tick;
                for a in apps.iter().take(5) {
                    println!(
                        "pid {:>6}  {:>6.1} fps  {:>6.2} ms  1% low {:>6.1}",
                        a.pid, a.fps, a.frame_ms, a.low_1pct
                    );
                }
                println!("--");
            }
        }

        stop_session();
        // SAFETY: closing the consumer handle opened above, once.
        unsafe {
            let _ = CloseTrace(PROCESSTRACE_HANDLE { Value: trace.Value });
        }
        let _ = consumer.join();
        Ok(())
    }

    fn now_filetime_ms() -> f64 {
        // SAFETY: no arguments.
        let ft =
            unsafe { windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime() };
        let t = (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime);
        t as f64 / 10_000.0
    }
}

#[cfg(windows)]
mod service {
    use std::sync::atomic::AtomicBool;
    use std::sync::{Arc, OnceLock};

    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{ERROR_CALL_NOT_IMPLEMENTED, NO_ERROR};
    use windows::Win32::System::Services::{
        RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_CONTROL_INTERROGATE,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_RUNNING, SERVICE_START_PENDING,
        SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
        SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };

    const NAME: &str = "vanta-fps";

    fn stop_flag() -> &'static Arc<AtomicBool> {
        static STOP: OnceLock<Arc<AtomicBool>> = OnceLock::new();
        STOP.get_or_init(|| Arc::new(AtomicBool::new(false)))
    }

    fn status_handle() -> &'static OnceLock<usize> {
        static HANDLE: OnceLock<usize> = OnceLock::new();
        &HANDLE
    }

    fn report(state: SERVICE_STATUS_CURRENT_STATE, exit: u32) {
        let Some(&h) = status_handle().get() else {
            return;
        };
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwControlsAccepted: if state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN
            } else {
                0
            },
            dwWin32ExitCode: exit,
            dwWaitHint: 3_000,
            ..Default::default()
        };
        // SAFETY: `h` is the handle RegisterServiceCtrlHandlerExW returned.
        let _ = unsafe { SetServiceStatus(SERVICE_STATUS_HANDLE(h as *mut _), &status) };
    }

    unsafe extern "system" fn handler(
        control: u32,
        _event: u32,
        _data: *mut core::ffi::c_void,
        _context: *mut core::ffi::c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                report(SERVICE_STOP_PENDING, 0);
                super::etw::request_stop(stop_flag());
                NO_ERROR.0
            }
            SERVICE_CONTROL_INTERROGATE => NO_ERROR.0,
            _ => ERROR_CALL_NOT_IMPLEMENTED.0,
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let name: Vec<u16> = NAME.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `name` is NUL-terminated and `handler` has the right
        // signature; called once, from the dispatcher's thread.
        let Ok(h) =
            (unsafe { RegisterServiceCtrlHandlerExW(PCWSTR(name.as_ptr()), Some(handler), None) })
        else {
            return;
        };
        let _ = status_handle().set(h.0 as usize);
        report(SERVICE_START_PENDING, 0);
        report(SERVICE_RUNNING, 0);
        let result = super::etw::run(stop_flag(), false);
        report(SERVICE_STOPPED, u32::from(result.is_err()));
    }

    pub fn dispatch() {
        let mut name: Vec<u16> = NAME.encode_utf16().chain(std::iter::once(0)).collect();
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(name.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW::default(),
        ];
        // SAFETY: `table` ends with a null entry and outlives the call,
        // which returns when the service stops.
        if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) }.is_err() {
            eprintln!("vanta-fps is a Windows service; use --console to run it by hand");
        }
    }
}
