//! `vanta-fps`: the Windows service that measures frame rates.
//!
//! It starts a real-time ETW session (which needs LocalSystem or an
//! administrator), enables the DXGI and Direct3D 9 runtime providers and
//! counts their `Present` events per process. Four times a second it
//! publishes the rates in the shared memory block described in the library.
//! Nothing is injected into any program, so anti-cheat systems are not
//! involved. For the same rights it also reads the processor's temperature
//! and power, when asked ([`processor`]).
//!
//! `vanta-fps --console` runs the same loop in a console (elevated), and
//! prints what it measures, for testing; `--for <seconds>` ends it on its
//! own, `--while <process id>` when that process ends (the overlay's check
//! starts it so), `--modes` follows present modes all along.
#![allow(unsafe_code)]
#![cfg_attr(not(windows), allow(dead_code))]
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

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
        let owner = args
            .iter()
            .position(|a| a == "--while")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<u32>().ok());
        if let Some(pid) = owner {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{
                OpenProcess, WaitForSingleObject, INFINITE, PROCESS_SYNCHRONIZE,
            };
            // SAFETY: a handle to wait on, closed after the wait.
            let Ok(process) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
                eprintln!("vanta-fps: no process {pid}");
                std::process::exit(1);
            };
            let handle = process.0 as usize;
            let stop = std::sync::Arc::clone(&stop);
            std::thread::spawn(move || {
                let process = windows::Win32::Foundation::HANDLE(handle as *mut core::ffi::c_void);
                // SAFETY: the handle opened above, waited on and closed here.
                unsafe {
                    WaitForSingleObject(process, INFINITE);
                    let _ = CloseHandle(process);
                }
                etw::request_stop(&stop);
            });
        }
        let modes = args.iter().any(|a| a == "--modes");
        processor::start(true);
        if let Err(e) = etw::run(&stop, true, modes) {
            eprintln!("vanta-fps: {e}");
            std::process::exit(1);
        }
        return;
    }
    service::dispatch();
}

#[cfg(windows)]
mod processor;

#[cfg(windows)]
mod etw {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use windows::core::{GUID, PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Diagnostics::Etw::{
        CloseTrace, ControlTraceW, EnableTraceEx2, OpenTraceW, ProcessTrace, StartTraceW,
        TdhGetProperty, TdhGetPropertySize, CONTROLTRACE_HANDLE, ENABLE_TRACE_PARAMETERS,
        ENABLE_TRACE_PARAMETERS_VERSION_2, EVENT_CONTROL_CODE_DISABLE_PROVIDER,
        EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_FILTER_DESCRIPTOR, EVENT_FILTER_TYPE_EVENT_ID,
        EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW, EVENT_TRACE_PROPERTIES,
        EVENT_TRACE_REAL_TIME_MODE, PROCESSTRACE_HANDLE, PROCESS_TRACE_MODE_EVENT_RECORD,
        PROCESS_TRACE_MODE_RAW_TIMESTAMP, PROCESS_TRACE_MODE_REAL_TIME, PROPERTY_DATA_DESCRIPTOR,
        TRACE_LEVEL_INFORMATION, TRACE_LEVEL_VERBOSE, WNODE_FLAG_TRACED_GUID,
    };
    use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
    use windows::Win32::System::SystemInformation::GetTickCount64;
    use windows::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
    };

    use vanta_fps::memory::{asked as asked_event, Written};
    use vanta_fps::modes::{plane_submission, Event, Modes};
    use vanta_fps::stats::FrameLog;
    use vanta_fps::{Block, MAX_APPS};

    const SESSION: &str = "VANTA-FPS";

    /// Microsoft-Windows-DXGI.
    const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9);
    /// Microsoft-Windows-D3D9.
    const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9);
    /// DXGI `Present_Start` and `PresentMultiplaneOverlay_Start`.
    const DXGI_PRESENT: [u16; 2] = [42, 55];
    /// D3D9 `Present_Start`.
    const D3D9_PRESENT: u16 = 1;

    // Present modes (`vanta_fps::modes`): the graphics kernel's and
    // Win32k's events, as PresentMon reads them.
    /// Microsoft-Windows-DxgKrnl.
    const DXGKRNL: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D);
    /// Microsoft-Windows-Win32k.
    const WIN32K: GUID = GUID::from_u128(0x8C416C79_D49B_4F01_A467_E56D3AA8234C);
    const BLIT: u16 = 0x00A6;
    const FLIP: u16 = 0x00A8;
    const FLIP_MPO: u16 = 0x00FC;
    const PRESENT_HISTORY: u16 = 0x00AB;
    const PRESENT_HISTORY_DETAILED: u16 = 0x00D7;
    const QUEUE_PACKET: u16 = 0x00B2;
    const INDEPENDENT_FLIP: u16 = 0x010A;
    const MMIO_FLIP: u16 = 0x0074;
    const MMIO_FLIP_PLANE: u16 = 0x0103;
    const VSYNC_PLANES: u16 = 0x0111;
    const HSYNC_PLANES: u16 = 0x017E;
    const DXGKRNL_EVENTS: [u16; 11] = [
        BLIT,
        FLIP,
        FLIP_MPO,
        PRESENT_HISTORY,
        PRESENT_HISTORY_DETAILED,
        QUEUE_PACKET,
        INDEPENDENT_FLIP,
        MMIO_FLIP,
        MMIO_FLIP_PLANE,
        VSYNC_PLANES,
        HSYNC_PLANES,
    ];
    /// DxgKrnl's keyword its events above share.
    const DXGKRNL_KEYWORD: u64 = 0x1;
    const SURFACE: u16 = 0x00C9;
    const TOKEN_STATE: u16 = 0x012D;
    const WIN32K_EVENTS: [u16; 2] = [SURFACE, TOKEN_STATE];
    /// Win32k's keyword its events above share.
    const WIN32K_KEYWORD: u64 = 0x1000;
    /// `QueuePacket_Start`'s packet types of a flip's submission.
    const PACKET_MMIO_FLIP: u32 = 3;
    const PACKET_SOFTWARE: u32 = 7;
    /// `TokenStateChanged`'s "in frame".
    const IN_FRAME: u32 = 3;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn log() -> &'static Mutex<FrameLog> {
        static LOG: OnceLock<Mutex<FrameLog>> = OnceLock::new();
        LOG.get_or_init(Mutex::default)
    }

    fn modes() -> &'static Mutex<Modes> {
        static MODES: OnceLock<Mutex<Modes>> = OnceLock::new();
        MODES.get_or_init(Mutex::default)
    }

    /// Whether present modes are followed now.
    static FOLLOWING_MODES: AtomicBool = AtomicBool::new(false);

    /// The performance counter's value `ticks` in ms: the clock of the
    /// events and of [`now_ms`]. As system time the events would be off by
    /// as much as Windows' clock is set right after the session began (the
    /// PC woke up, the internet's time came), and every frame then seems
    /// long gone, or yet to come.
    fn counter_ms(ticks: i64) -> f64 {
        static A_SECOND: OnceLock<i64> = OnceLock::new();
        let a_second = *A_SECOND.get_or_init(|| {
            let mut n = 0;
            // SAFETY: an out-parameter; it never fails, and never changes
            // while Windows runs.
            let _ = unsafe { QueryPerformanceFrequency(&mut n) };
            n.max(1)
        });
        ticks as f64 * 1_000.0 / a_second as f64
    }

    fn now_ms() -> f64 {
        let mut ticks = 0;
        // SAFETY: an out-parameter; it never fails.
        let _ = unsafe { QueryPerformanceCounter(&mut ticks) };
        counter_ms(ticks)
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
        let at = counter_ms(header.TimeStamp);
        if present {
            if let Ok(mut log) = log().lock() {
                log.frame(header.ProcessId, at);
            }
        }
        if !FOLLOWING_MODES.load(Ordering::Relaxed) {
            return;
        }
        let event = if present {
            Some(Event::PresentStart {
                pid: header.ProcessId,
                tid: header.ThreadId,
            })
        } else if header.ProviderId == DXGKRNL {
            kernel_event(record, id)
        } else if header.ProviderId == WIN32K {
            win32k_event(record, id)
        } else {
            None
        };
        if let Some(event) = event {
            if let Ok(mut modes) = modes().lock() {
                modes.event(at, event);
            }
        }
    }

    /// The property `name` (NUL-terminated UTF-16) of `record`, an unsigned
    /// number of up to 8 bytes; `index` within an array (`u32::MAX`: not
    /// one).
    fn number(record: &EVENT_RECORD, name: &[u16], index: u32) -> Option<u64> {
        let descriptor = [PROPERTY_DATA_DESCRIPTOR {
            PropertyName: name.as_ptr() as u64,
            ArrayIndex: index,
            Reserved: 0,
        }];
        let mut size = 0u32;
        // SAFETY: `record` is the event ETW passed; `name` is
        // NUL-terminated and outlives both calls; the buffer is as large
        // as the size asked for.
        unsafe {
            if TdhGetPropertySize(record, None, &descriptor, &mut size) != 0
                || size == 0
                || size > 8
            {
                return None;
            }
            let mut buf = [0u8; 8];
            if TdhGetProperty(record, None, &descriptor, &mut buf[..size as usize]) != 0 {
                return None;
            }
            Some(u64::from_le_bytes(buf))
        }
    }

    /// The names of the properties read, as TDH wants them.
    struct Names {
        redirected: Vec<u16>,
        model: Vec<u16>,
        packet_type: Vec<u16>,
        submit: Vec<u16>,
        present: Vec<u16>,
        flip_submit: Vec<u16>,
        plane_count: Vec<u16>,
        flip_entries: Vec<u16>,
        address: Vec<u16>,
        scanned: Vec<u16>,
        luid: Vec<u16>,
        count: Vec<u16>,
        bind: Vec<u16>,
        state: Vec<u16>,
        independent: Vec<u16>,
    }

    fn names() -> &'static Names {
        static NAMES: OnceLock<Names> = OnceLock::new();
        NAMES.get_or_init(|| Names {
            redirected: wide("bRedirectedPresent"),
            model: wide("Model"),
            packet_type: wide("PacketType"),
            submit: wide("SubmitSequence"),
            present: wide("bPresent"),
            flip_submit: wide("FlipSubmitSequence"),
            plane_count: wide("PlaneCount"),
            flip_entries: wide("FlipEntryCount"),
            address: wide("PresentIdOrPhysicalAddress"),
            scanned: wide("ScannedPhysicalAddress"),
            luid: wide("CompositionSurfaceLuid"),
            count: wide("PresentCount"),
            bind: wide("BindId"),
            state: wide("NewState"),
            independent: wide("IndependentFlip"),
        })
    }

    const ONE: u32 = u32::MAX;

    /// A graphics kernel event as the modes read it.
    fn kernel_event(record: &EVENT_RECORD, id: u16) -> Option<Event> {
        let n = names();
        let tid = record.EventHeader.ThreadId;
        let pid = record.EventHeader.ProcessId;
        Some(match id {
            BLIT => Event::Blit {
                pid,
                tid,
                redirected: number(record, &n.redirected, ONE).unwrap_or(0) != 0,
            },
            FLIP | FLIP_MPO => Event::Flip { pid, tid },
            PRESENT_HISTORY | PRESENT_HISTORY_DETAILED => Event::PresentHistory {
                pid,
                tid,
                model: number(record, &n.model, ONE)? as u32,
            },
            QUEUE_PACKET => {
                let kind = number(record, &n.packet_type, ONE)? as u32;
                let present = number(record, &n.present, ONE).unwrap_or(0) != 0;
                if !(present || kind == PACKET_MMIO_FLIP || kind == PACKET_SOFTWARE) {
                    return None;
                }
                Event::Packet {
                    pid,
                    tid,
                    seq: number(record, &n.submit, ONE)? as u32,
                }
            }
            INDEPENDENT_FLIP => Event::IndependentFlip {
                seq: number(record, &n.submit, ONE)? as u32,
            },
            MMIO_FLIP => Event::MmioFlip {
                seq: number(record, &n.flip_submit, ONE)? as u32,
            },
            MMIO_FLIP_PLANE => Event::MmioFlip {
                seq: plane_submission(number(record, &n.flip_submit, ONE)?),
            },
            VSYNC_PLANES | HSYNC_PLANES => {
                let planes = number(record, &n.plane_count, ONE)?.min(16) as u32;
                let address = if record.EventHeader.EventDescriptor.Version == 0 {
                    &n.scanned
                } else {
                    &n.address
                };
                let shown = (0..planes)
                    .filter(|&i| number(record, address, i).unwrap_or(0) != 0)
                    .count();
                let entries = number(record, &n.flip_entries, ONE)?.min(16) as u32;
                let seqs = (0..entries)
                    .filter_map(|i| number(record, &n.flip_submit, i))
                    .map(plane_submission)
                    .collect();
                Event::Planes {
                    seqs,
                    multi: shown > 1,
                }
            }
            _ => return None,
        })
    }

    /// A Win32k event as the modes read it.
    fn win32k_event(record: &EVENT_RECORD, id: u16) -> Option<Event> {
        let n = names();
        let key = (
            number(record, &n.luid, ONE)?,
            number(record, &n.count, ONE)?,
            number(record, &n.bind, ONE)?,
        );
        match id {
            SURFACE => Some(Event::Surface {
                pid: record.EventHeader.ProcessId,
                tid: record.EventHeader.ThreadId,
                key,
            }),
            TOKEN_STATE if number(record, &n.state, ONE)? as u32 == IN_FRAME => {
                Some(Event::InFrame {
                    key,
                    independent: number(record, &n.independent, ONE).unwrap_or(0) != 0,
                })
            }
            _ => None,
        }
    }

    /// Turns `provider`'s `events` (under `keyword`) on or off in `session`.
    fn follow(
        session: CONTROLTRACE_HANDLE,
        provider: &GUID,
        keyword: u64,
        events: &[u16],
        on: bool,
    ) -> bool {
        // EVENT_FILTER_EVENT_ID: keep these, then their count, then them.
        let mut filter: Vec<u8> = vec![1, 0];
        filter.extend_from_slice(&(events.len() as u16).to_le_bytes());
        for e in events {
            filter.extend_from_slice(&e.to_le_bytes());
        }
        let mut descriptor = EVENT_FILTER_DESCRIPTOR {
            Ptr: filter.as_ptr() as u64,
            Size: filter.len() as u32,
            Type: EVENT_FILTER_TYPE_EVENT_ID,
        };
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: &mut descriptor,
            FilterDescCount: 1,
            ..Default::default()
        };
        let code = if on {
            EVENT_CONTROL_CODE_ENABLE_PROVIDER
        } else {
            EVENT_CONTROL_CODE_DISABLE_PROVIDER
        };
        // SAFETY: a running session; the GUID, the parameters and the
        // filter they point at outlive the call.
        let err = unsafe {
            EnableTraceEx2(
                session,
                provider,
                code.0,
                TRACE_LEVEL_VERBOSE as u8,
                keyword,
                0,
                0,
                Some(&parameters),
            )
        };
        err == ERROR_SUCCESS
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
            // The performance counter ([`counter_ms`]).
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
        let name = wide(&vanta_fps::object_name(SESSION));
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

    /// Set with `stop`, so a service at rest sleeps until it is wanted or
    /// told to end, and never wakes just to look.
    pub fn stop_event() -> Option<HANDLE> {
        static EVENT: OnceLock<usize> = OnceLock::new();
        let raw = *EVENT.get_or_init(|| {
            // SAFETY: an unnamed manual-reset event, kept for the life of
            // the process.
            unsafe { CreateEventW(None, true, false, PCWSTR::null()) }.map_or(0, |h| h.0 as usize)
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
    pub fn run(stop: &Arc<AtomicBool>, print: bool, always_modes: bool) -> Result<(), String> {
        let mut shared = Written::create(&Block::default())?;
        let wanted = asked_event(vanta_fps::WANTED_NAME)?;
        let modes_wanted = asked_event(vanta_fps::MODES_WANTED_NAME)?;
        let modes_asked = move || {
            // SAFETY: the event created above, polled; closed at the end.
            always_modes || unsafe { WaitForSingleObject(modes_wanted, 0) == WAIT_OBJECT_0 }
        };
        // A console run (`print`) measures without being asked.
        let asked = |wait_ms: u32| {
            // SAFETY: the event created above, for each wait and at the end.
            print || unsafe { WaitForSingleObject(wanted, wait_ms) == WAIT_OBJECT_0 }
        };
        let ending = stop_event();
        // One before this that was ended by force left its session: with
        // nobody to read it, it fills up, and then no program can count
        // frames.
        stop_session();
        let mut result = Ok(());
        while !stop.load(Ordering::Relaxed) {
            // At rest: nothing is traced, and the thread sleeps until a
            // reader says it wants frame rates or the service is told to end.
            let is_wanted = print
                || match ending {
                    // SAFETY: two live events of this process.
                    Some(ending) => unsafe {
                        WaitForMultipleObjects(&[wanted, ending], false, INFINITE) == WAIT_OBJECT_0
                    },
                    None => asked(2_000),
                };
            if !is_wanted {
                continue;
            }
            result = measure(stop, print, &mut shared, &asked, &modes_asked);
            if result.is_err() {
                break;
            }
            // Nobody reads any more: the block says so by going stale, and
            // the frames seen are forgotten.
            if let Ok(mut log) = log().lock() {
                *log = FrameLog::default();
            }
        }
        // SAFETY: closing the events created above, once each.
        unsafe {
            let _ = CloseHandle(wanted);
            let _ = CloseHandle(modes_wanted);
        }
        result
    }

    /// Traces and publishes for as long as readers keep asking, or until
    /// `stop`.
    fn measure(
        stop: &Arc<AtomicBool>,
        print: bool,
        shared: &mut Written<Block>,
        asked: &dyn Fn(u32) -> bool,
        modes_asked: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        // A session left over from a crash keeps its name; stop it first.
        stop_session();
        let name = wide(&vanta_fps::object_name(SESSION));
        let mut props = Properties::new();
        let mut session = CONTROLTRACE_HANDLE::default();
        // SAFETY: `props` is a properly sized buffer, `name` NUL-terminated.
        let err = unsafe { StartTraceW(&mut session, PCWSTR(name.as_ptr()), props.as_mut()) };
        if err != ERROR_SUCCESS {
            return Err(format!(
                "could not start the ETW session ({}): it needs to run as a service or elevated",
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

        let mut logger_name = wide(&vanta_fps::object_name(SESSION));
        let mut logfile = EVENT_TRACE_LOGFILEW {
            LoggerName: PWSTR(logger_name.as_mut_ptr()),
            ..Default::default()
        };
        logfile.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME
            | PROCESS_TRACE_MODE_EVENT_RECORD
            | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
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

        // Event times are the performance counter's; the block uses
        // GetTickCount64. The offset between the two is taken once per
        // publish.
        let mut printed = 0u64;
        // SAFETY: no arguments.
        let mut asked_at = unsafe { GetTickCount64() };
        // Present modes: followed while a reader asks for them, and up to
        // `WANTED_FOR_MS` after.
        let mut modes_at: Option<u64> = None;
        let mut following = false;
        while !stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            // Somebody else stopped the session: a reader that still asks
            // gets a new one.
            if consumer.is_finished() {
                break;
            }
            // SAFETY: no arguments.
            let tick = unsafe { GetTickCount64() };
            if asked(0) {
                asked_at = tick;
            } else if tick.saturating_sub(asked_at) > vanta_fps::WANTED_FOR_MS {
                break;
            }
            if modes_asked() {
                modes_at = Some(tick);
            }
            let want_modes =
                modes_at.is_some_and(|at| tick.saturating_sub(at) <= vanta_fps::WANTED_FOR_MS);
            if want_modes != following {
                let kernel = follow(
                    session,
                    &DXGKRNL,
                    DXGKRNL_KEYWORD,
                    &DXGKRNL_EVENTS,
                    want_modes,
                );
                let win32k = follow(session, &WIN32K, WIN32K_KEYWORD, &WIN32K_EVENTS, want_modes);
                if want_modes && !(kernel && win32k) {
                    // Not followed: neither stays on, and it is not tried again
                    // until asked again.
                    follow(session, &DXGKRNL, DXGKRNL_KEYWORD, &DXGKRNL_EVENTS, false);
                    follow(session, &WIN32K, WIN32K_KEYWORD, &WIN32K_EVENTS, false);
                    modes_at = None;
                } else {
                    following = want_modes;
                    FOLLOWING_MODES.store(following, Ordering::Relaxed);
                    if let Ok(mut modes) = modes().lock() {
                        *modes = Modes::default();
                    }
                }
            }
            let now = now_ms();
            let offset = tick as f64 - now;
            let mut apps = match log().lock() {
                Ok(mut log) => log.snapshot(now, |t| (t + offset).max(0.0) as u64),
                Err(_) => Vec::new(),
            };
            // Of each program's presents of the last second, how many told
            // their mode, and how late the events come (for the console's
            // line).
            let mut told = Vec::new();
            let mut late = None;
            if following {
                if let Ok(mut modes) = modes().lock() {
                    // The events' own clock: they come late, a buffer at a
                    // time.
                    modes.settle_to_events();
                    late = (modes.latest() > 0.0).then(|| now - modes.latest());
                    for app in &mut apps {
                        app.mode = modes.mode(app.pid) as u32;
                        told.push(modes.told(app.pid));
                    }
                }
            }
            let mut block = Block {
                written_ms: tick,
                count: apps.len().min(MAX_APPS) as u32,
                ..Block::default()
            };
            for (slot, app) in block.apps.iter_mut().zip(&apps) {
                *slot = *app;
            }
            shared.publish(&block);
            if print && tick - printed >= 1_000 {
                printed = tick;
                for (i, a) in apps.iter().enumerate().take(5) {
                    let of = told
                        .get(i)
                        .map(|(k, n)| format!("  ({k} of {n} told)"))
                        .unwrap_or_default();
                    println!(
                        "pid {:>6}  {:>6.1} fps  {:>6.2} ms  1% low {:>6.1}  {}{of}",
                        a.pid,
                        a.fps,
                        a.frame_ms,
                        a.low_1pct,
                        a.present_mode().name()
                    );
                }
                match late {
                    Some(ms) => println!("-- events {ms:.0} ms late"),
                    None => println!("--"),
                }
            }
        }

        FOLLOWING_MODES.store(false, Ordering::Relaxed);
        stop_session();
        // SAFETY: closing the consumer handle opened above, once.
        unsafe {
            let _ = CloseTrace(PROCESSTRACE_HANDLE { Value: trace.Value });
        }
        let _ = consumer.join();
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Both sides of "how long ago" are of one clock, and that one is
        /// never set.
        #[test]
        fn a_moment_is_as_long_ago_as_it_was() {
            let mut ticks = 0;
            // SAFETY: an out-parameter.
            unsafe { QueryPerformanceCounter(&mut ticks) }.unwrap();
            let began = std::time::Instant::now();
            std::thread::sleep(Duration::from_millis(50));
            let ago = now_ms() - counter_ms(ticks);
            let really = began.elapsed().as_secs_f64() * 1_000.0;
            assert!((ago - really).abs() < 5.0, "{ago} ms, really {really}");
        }

        #[test]
        fn the_session_keeps_the_time_the_counter_tells() {
            let mut all = Properties::new();
            // SAFETY: the structure `Properties` holds.
            let p = unsafe { &*all.as_mut() };
            assert_eq!(p.Wnode.ClientContext, 1, "1: the performance counter");
        }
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
        super::processor::start(false);
        let result = super::etw::run(stop_flag(), false, false);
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
