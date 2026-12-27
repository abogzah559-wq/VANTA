//! Windows' audio started again, so that it reads the microphone's effects
//! anew (`06` M1): the service that knows the devices, the one that plays
//! and records, and whatever of others' depends on them. In the elevated
//! task only. Every program's sound stops for a second or two.
#![allow(unsafe_code)]

use std::time::{Duration, Instant};

use windows::core::{Error, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{
    ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_NOT_ACTIVE, ERROR_TIMEOUT, WIN32_ERROR,
};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, EnumDependentServicesW, OpenSCManagerW, OpenServiceW,
    QueryServiceStatus, StartServiceW, ENUM_SERVICE_STATUSW, SC_HANDLE, SC_MANAGER_CONNECT,
    SERVICE_ACTIVE, SERVICE_CONTROL_STOP, SERVICE_ENUMERATE_DEPENDENTS, SERVICE_QUERY_STATUS,
    SERVICE_RUNNING, SERVICE_START, SERVICE_STATUS, SERVICE_STATUS_CURRENT_STATE, SERVICE_STOP,
    SERVICE_STOPPED,
};

/// Knows the devices and their effects; `Audiosrv` depends on it.
const DEVICES: &str = "AudioEndpointBuilder";
const AUDIO: &str = "Audiosrv";

/// One service's stop, or start, at the longest.
const MOST: Duration = Duration::from_secs(20);
const LOOK: Duration = Duration::from_millis(50);

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by this module, closed once.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

struct Service(Handle);

impl Service {
    fn open(manager: &Handle, name: &str) -> Result<Service> {
        let rights =
            SERVICE_STOP | SERVICE_START | SERVICE_QUERY_STATUS | SERVICE_ENUMERATE_DEPENDENTS;
        // SAFETY: an open manager; the name lives for the call.
        unsafe { OpenServiceW(manager.0, &HSTRING::from(name), rights) }.map(|h| Service(Handle(h)))
    }

    fn wait(&self, state: SERVICE_STATUS_CURRENT_STATE) -> Result<()> {
        let end = Instant::now() + MOST;
        loop {
            let mut status = SERVICE_STATUS::default();
            // SAFETY: an open service; Windows writes into `status`.
            unsafe { QueryServiceStatus(self.0 .0, &mut status) }?;
            if status.dwCurrentState == state {
                return Ok(());
            }
            if Instant::now() >= end {
                return Err(Error::from_hresult(ERROR_TIMEOUT.to_hresult()));
            }
            std::thread::sleep(LOOK);
        }
    }

    fn stop(&self) -> Result<()> {
        let mut status = SERVICE_STATUS::default();
        // SAFETY: as above.
        match unsafe { ControlService(self.0 .0, SERVICE_CONTROL_STOP, &mut status) } {
            Err(e) if WIN32_ERROR::from_error(&e) == Some(ERROR_SERVICE_NOT_ACTIVE) => Ok(()),
            Err(e) => Err(e),
            Ok(()) => self.wait(SERVICE_STOPPED),
        }
    }

    fn start(&self) -> Result<()> {
        // SAFETY: as above; no arguments.
        match unsafe { StartServiceW(self.0 .0, None) } {
            Err(e) if WIN32_ERROR::from_error(&e) == Some(ERROR_SERVICE_ALREADY_RUNNING) => {}
            begun => begun?,
        }
        self.wait(SERVICE_RUNNING)
    }

    /// The running services that need this one, in the order they are to be
    /// stopped.
    fn dependents(&self) -> Vec<String> {
        let (mut bytes, mut count) = (0u32, 0u32);
        // SAFETY: asks for the size only.
        let _ = unsafe {
            EnumDependentServicesW(self.0 .0, SERVICE_ACTIVE, None, 0, &mut bytes, &mut count)
        };
        if bytes == 0 {
            return Vec::new();
        }
        // Whole entries, so that it is aligned for them; the names follow
        // in the same memory.
        let size = size_of::<ENUM_SERVICE_STATUSW>();
        let mut found = vec![ENUM_SERVICE_STATUSW::default(); (bytes as usize).div_ceil(size)];
        // SAFETY: as long as Windows asked for; the names point into it.
        unsafe {
            let read = EnumDependentServicesW(
                self.0 .0,
                SERVICE_ACTIVE,
                Some(found.as_mut_ptr()),
                (found.len() * size) as u32,
                &mut bytes,
                &mut count,
            );
            if read.is_err() {
                return Vec::new();
            }
            found[..count as usize]
                .iter()
                .filter_map(|s| PCWSTR(s.lpServiceName.0).to_string().ok())
                .collect()
        }
    }
}

/// Stops and starts Windows' audio. An error: a service did not come back;
/// each was tried.
pub fn restart() -> Result<()> {
    // SAFETY: this computer's manager.
    let manager = Handle(unsafe { OpenSCManagerW(None, None, SC_MANAGER_CONNECT) }?);
    let devices = Service::open(&manager, DEVICES)?;
    let others = devices.dependents();
    let mut stopped = Vec::new();
    let mut result = Ok(());
    for name in &others {
        if let Ok(service) = Service::open(&manager, name) {
            result = result.and(service.stop());
            stopped.push(service);
        }
    }
    result = result.and(devices.stop());
    // Whatever went wrong, everything is started again.
    result = result.and(devices.start());
    for service in stopped.iter().rev() {
        result = result.and(service.start());
    }
    if !others.iter().any(|n| n.eq_ignore_ascii_case(AUDIO)) {
        result = result.and(Service::open(&manager, AUDIO).and_then(|s| s.start()));
    }
    result
}
