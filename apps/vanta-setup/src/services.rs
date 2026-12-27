//! Windows' services, as the installer needs them: the frame rate service
//! put there, changed and taken away, and 0.1.0's sensor service taken
//! away.
//!
//! `#![allow(unsafe_code)]`: the service manager's calls have no safe
//! wrapper.
#![allow(unsafe_code)]

use std::time::{Duration, Instant};

use windows::core::{Error, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DOES_NOT_EXIST, ERROR_SERVICE_MARKED_FOR_DELETE,
    ERROR_SERVICE_NOT_ACTIVE,
};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService,
    CreateServiceW, DeleteService, OpenSCManagerW, OpenServiceW, QueryServiceConfigW,
    QueryServiceStatus, StartServiceW, ENUM_SERVICE_TYPE, QUERY_SERVICE_CONFIGW, SC_ACTION,
    SC_ACTION_RESTART, SC_HANDLE, SC_MANAGER_CONNECT, SC_MANAGER_CREATE_SERVICE,
    SERVICE_ALL_ACCESS, SERVICE_AUTO_START, SERVICE_CONFIG_DESCRIPTION,
    SERVICE_CONFIG_FAILURE_ACTIONS, SERVICE_CONFIG_FAILURE_ACTIONS_FLAG, SERVICE_CONTROL_STOP,
    SERVICE_DESCRIPTIONW, SERVICE_ERROR_NORMAL, SERVICE_FAILURE_ACTIONSW,
    SERVICE_FAILURE_ACTIONS_FLAG, SERVICE_START_TYPE, SERVICE_STATUS, SERVICE_STOPPED,
    SERVICE_WIN32_OWN_PROCESS,
};

/// How a service is set up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// Its program, quoted, with its arguments.
    pub command: String,
    /// Windows' start type (2: with Windows).
    pub start: u32,
    pub running: bool,
}

/// What the installer asks of the service manager (tests: a stand-in).
pub trait Services {
    /// `name` as it is; none when there is no such service.
    fn look(&self, name: &str) -> Result<Option<Service>, String>;
    /// Makes `name`, or changes the one that is there; does not start it.
    fn put(&self, name: &str, title: &str, about: &str, service: &Service) -> Result<(), String>;
    fn start(&self, name: &str) -> Result<(), String>;
    /// Stops it and waits until it has; fine when it does not run or is not
    /// there.
    fn stop(&self, name: &str) -> Result<(), String>;
    /// Takes it away, stopped; fine when it is not there.
    fn remove(&self, name: &str) -> Result<(), String>;
    /// Another hold of the same manager, for the way back.
    fn again(&self) -> Box<dyn Services>;
}

/// How long a service may take to stop.
const TO_STOP: Duration = Duration::from_secs(20);

/// Restarted after 5, 10 and 30 s when it ends by itself; counted anew
/// after a minute.
const AGAIN: [u32; 3] = [5_000, 10_000, 30_000];
const COUNTED: u32 = 60;

/// This computer's.
pub struct Windows;

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: opened by this module, closed once.
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn said(e: &Error) -> String {
    format!("{} ({:#010x})", e.message(), e.code().0)
}

fn is(e: &Error, code: windows::Win32::Foundation::WIN32_ERROR) -> bool {
    e.code() == code.to_hresult()
}

fn manager(access: u32) -> Result<Handle, String> {
    // SAFETY: this computer's manager and its running services.
    unsafe { OpenSCManagerW(None, None, access) }
        .map(Handle)
        .map_err(|e| said(&e))
}

fn open(manager: &Handle, name: &str) -> Result<Option<Handle>, String> {
    // SAFETY: a live manager and a NUL-terminated name.
    match unsafe { OpenServiceW(manager.0, &HSTRING::from(name), SERVICE_ALL_ACCESS) } {
        Ok(h) => Ok(Some(Handle(h))),
        Err(e) if is(&e, ERROR_SERVICE_DOES_NOT_EXIST) => Ok(None),
        Err(e) => Err(format!("{name}: {}", said(&e))),
    }
}

fn state(service: &Handle) -> Result<SERVICE_STATUS, String> {
    let mut status = SERVICE_STATUS::default();
    // SAFETY: a live service and an out-parameter.
    unsafe { QueryServiceStatus(service.0, &mut status) }.map_err(|e| said(&e))?;
    Ok(status)
}

impl Services for Windows {
    fn again(&self) -> Box<dyn Services> {
        Box::new(Windows)
    }

    fn look(&self, name: &str) -> Result<Option<Service>, String> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let Some(service) = open(&manager, name)? else {
            return Ok(None);
        };
        let mut needed = 0u32;
        // SAFETY: the first call only asks for the length; the second's
        // buffer is that long and 8-byte aligned; the text it points to lies
        // in the buffer and is copied before that goes.
        unsafe {
            let _ = QueryServiceConfigW(service.0, None, 0, &mut needed);
            let mut store = vec![0u64; (needed as usize).div_ceil(8).max(1)];
            let config = store.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
            QueryServiceConfigW(service.0, Some(config), needed, &mut needed)
                .map_err(|e| said(&e))?;
            let config = &*config;
            Ok(Some(Service {
                command: text(config.lpBinaryPathName),
                start: config.dwStartType.0,
                running: state(&service)?.dwCurrentState != SERVICE_STOPPED,
            }))
        }
    }

    fn put(&self, name: &str, title: &str, about: &str, service: &Service) -> Result<(), String> {
        let manager = manager(SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE)?;
        let (command, title) = (HSTRING::from(&service.command), HSTRING::from(title));
        let kind = SERVICE_WIN32_OWN_PROCESS;
        let start = SERVICE_START_TYPE(service.start);
        let handle = match open(&manager, name)? {
            Some(handle) => {
                // SAFETY: a live service, NUL-terminated strings that
                // outlive the call; none keeps what is there.
                unsafe {
                    ChangeServiceConfigW(
                        handle.0,
                        ENUM_SERVICE_TYPE(kind.0),
                        start,
                        SERVICE_ERROR_NORMAL,
                        &command,
                        None,
                        None,
                        None,
                        &HSTRING::from("LocalSystem"),
                        None,
                        &title,
                    )
                }
                .map_err(|e| format!("{name}: {}", said(&e)))?;
                handle
            }
            None => self.make(&manager, name, &title, &command, start)?,
        };
        let mut about: Vec<u16> = about.encode_utf16().chain([0]).collect();
        let description = SERVICE_DESCRIPTIONW {
            lpDescription: PWSTR(about.as_mut_ptr()),
        };
        let mut again = AGAIN.map(|ms| SC_ACTION {
            Type: SC_ACTION_RESTART,
            Delay: ms,
        });
        let failure = SERVICE_FAILURE_ACTIONSW {
            dwResetPeriod: COUNTED,
            cActions: again.len() as u32,
            lpsaActions: again.as_mut_ptr(),
            ..Default::default()
        };
        // Also when it ended by itself and said that something failed.
        let also = SERVICE_FAILURE_ACTIONS_FLAG {
            fFailureActionsOnNonCrashFailures: true.into(),
        };
        // SAFETY: a live service; the structures are those of their levels
        // and live, with what they point to, through the calls.
        unsafe {
            ChangeServiceConfig2W(
                handle.0,
                SERVICE_CONFIG_DESCRIPTION,
                Some((&raw const description).cast()),
            )
            .and_then(|()| {
                ChangeServiceConfig2W(
                    handle.0,
                    SERVICE_CONFIG_FAILURE_ACTIONS,
                    Some((&raw const failure).cast()),
                )
            })
            .and_then(|()| {
                ChangeServiceConfig2W(
                    handle.0,
                    SERVICE_CONFIG_FAILURE_ACTIONS_FLAG,
                    Some((&raw const also).cast()),
                )
            })
        }
        .map_err(|e| format!("{name}: {}", said(&e)))
    }

    fn start(&self, name: &str) -> Result<(), String> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let service = open(&manager, name)?.ok_or_else(|| format!("{name} is not there"))?;
        // SAFETY: a live service, no arguments.
        match unsafe { StartServiceW(service.0, None) } {
            Err(e) if !is(&e, ERROR_SERVICE_ALREADY_RUNNING) => {
                Err(format!("{name}: {}", said(&e)))
            }
            _ => Ok(()),
        }
    }

    fn stop(&self, name: &str) -> Result<(), String> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let Some(service) = open(&manager, name)? else {
            return Ok(());
        };
        stop(name, &service)
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        let manager = manager(SC_MANAGER_CONNECT)?;
        let Some(service) = open(&manager, name)? else {
            return Ok(());
        };
        stop(name, &service)?;
        // SAFETY: a live service opened with every right.
        match unsafe { DeleteService(service.0) } {
            Err(e) if !is(&e, ERROR_SERVICE_MARKED_FOR_DELETE) => {
                Err(format!("{name}: {}", said(&e)))
            }
            _ => Ok(()),
        }
    }
}

impl Windows {
    /// A new service. One of its name that was just taken away may still be
    /// on its way out: asked again for some seconds.
    fn make(
        &self,
        manager: &Handle,
        name: &str,
        title: &HSTRING,
        command: &HSTRING,
        start: SERVICE_START_TYPE,
    ) -> Result<Handle, String> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            // SAFETY: a live manager and NUL-terminated strings that
            // outlive the call; the local system account needs no password.
            let made = unsafe {
                CreateServiceW(
                    manager.0,
                    &HSTRING::from(name),
                    title,
                    SERVICE_ALL_ACCESS,
                    SERVICE_WIN32_OWN_PROCESS,
                    start,
                    SERVICE_ERROR_NORMAL,
                    command,
                    None,
                    None,
                    None,
                    None,
                    None,
                )
            };
            match made {
                Ok(h) => return Ok(Handle(h)),
                Err(e) if is(&e, ERROR_SERVICE_MARKED_FOR_DELETE) && Instant::now() < until => {
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(e) => return Err(format!("{name}: {}", said(&e))),
            }
        }
    }
}

fn stop(name: &str, service: &Handle) -> Result<(), String> {
    let mut status = SERVICE_STATUS::default();
    // SAFETY: a live service and an out-parameter.
    if let Err(e) = unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut status) } {
        if is(&e, ERROR_SERVICE_NOT_ACTIVE) {
            return Ok(());
        }
        // It may be on its way already: what counts is that it stops.
    }
    let until = Instant::now() + TO_STOP;
    while state(service)?.dwCurrentState != SERVICE_STOPPED {
        if Instant::now() > until {
            return Err(format!("{name} does not stop"));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// # Safety
/// `p` is null or points to a NUL-terminated string.
unsafe fn text(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: the caller's.
    unsafe { PCWSTR(p.0).to_string() }.unwrap_or_default()
}

/// The frame rate service whose program is `exe`.
pub fn frames(exe: &std::path::Path) -> Service {
    Service {
        // Quoted: the folder's name may hold a space.
        command: format!("\"{}\"", exe.display()),
        start: SERVICE_AUTO_START.0,
        running: true,
    }
}

/// A stand-in that keeps what it is told.
#[cfg(test)]
#[derive(Default, Clone)]
pub(crate) struct Kept(
    pub std::rc::Rc<std::cell::RefCell<std::collections::BTreeMap<String, Service>>>,
    /// The next call of this name fails.
    pub std::rc::Rc<std::cell::Cell<Option<&'static str>>>,
);

#[cfg(test)]
impl Kept {
    fn fine(&self, call: &'static str) -> Result<(), String> {
        if self.1.get() == Some(call) {
            self.1.set(None);
            return Err(format!("{call} refused"));
        }
        Ok(())
    }
}

#[cfg(test)]
impl Services for Kept {
    fn again(&self) -> Box<dyn Services> {
        Box::new(self.clone())
    }

    fn look(&self, name: &str) -> Result<Option<Service>, String> {
        Ok(self.0.borrow().get(name).cloned())
    }

    fn put(&self, name: &str, _: &str, _: &str, service: &Service) -> Result<(), String> {
        self.fine("put")?;
        let running = self.0.borrow().get(name).is_some_and(|s| s.running);
        let service = Service {
            running,
            ..service.clone()
        };
        self.0.borrow_mut().insert(name.to_owned(), service);
        Ok(())
    }

    fn start(&self, name: &str) -> Result<(), String> {
        self.fine("start")?;
        match self.0.borrow_mut().get_mut(name) {
            Some(s) => {
                s.running = true;
                Ok(())
            }
            None => Err(format!("{name} is not there")),
        }
    }

    fn stop(&self, name: &str) -> Result<(), String> {
        self.fine("stop")?;
        if let Some(s) = self.0.borrow_mut().get_mut(name) {
            s.running = false;
        }
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<(), String> {
        self.fine("remove")?;
        self.0.borrow_mut().remove(name);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_of_windows_is_read() {
        // The Windows Event Log runs on every Windows.
        let log = match Windows.look("EventLog") {
            Ok(found) => found.expect("the event log is there"),
            // Opened with every right, which only an administrator has.
            Err(e) => {
                assert!(e.contains("0x80070005"), "{e}");
                return;
            }
        };
        assert!(log.running && log.start == 2, "{log:?}");
        assert!(log.command.to_lowercase().contains("svchost"), "{log:?}");
    }

    #[test]
    fn a_service_that_is_not_there_is_none() {
        assert_eq!(Windows.look("vanta-no-such-service"), Ok(None));
        assert_eq!(Windows.stop("vanta-no-such-service"), Ok(()));
        assert_eq!(Windows.remove("vanta-no-such-service"), Ok(()));
    }

    #[test]
    fn the_service_s_program_is_quoted() {
        let s = frames(std::path::Path::new(
            r"C:\Program Files\VANTA\vanta-fps.exe",
        ));
        assert_eq!(s.command, "\"C:\\Program Files\\VANTA\\vanta-fps.exe\"");
        assert_eq!(s.start, 2);
    }
}
