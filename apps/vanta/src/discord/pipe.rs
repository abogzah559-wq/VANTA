//! The pipe of the Discord app on this PC, read and written at once: one
//! read waits all the time while the same thread writes, and a wake-up
//! (something to send) ends the wait.

#![allow(unsafe_code)]

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::Duration;

use windows::core::{HRESULT, HSTRING};
use windows::Win32::Foundation::{
    ERROR_IO_PENDING, ERROR_MORE_DATA, ERROR_PIPE_BUSY, GENERIC_READ, GENERIC_WRITE, HANDLE,
    WAIT_OBJECT_0, WAIT_TIMEOUT, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE, OPEN_EXISTING,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
};
use windows::Win32::System::Pipes::{GetNamedPipeServerSessionId, WaitNamedPipeW};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    CreateEventW, SetEvent, WaitForMultipleObjects, WaitForSingleObject, INFINITE,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

/// Discord's pipes, a number after it: one for each Discord that runs.
pub const PREFIX: &str = r"\\.\pipe\discord-ipc-";

/// How long a write may take: Discord reads at once or is gone.
const WRITE: Duration = Duration::from_secs(3);

/// A busy pipe is waited for this long.
const BUSY: Duration = Duration::from_millis(300);

type Io<T> = std::io::Result<T>;

fn io(e: windows::core::Error) -> std::io::Error {
    std::io::Error::other(e)
}

fn is(e: &windows::core::Error, code: WIN32_ERROR) -> bool {
    e.code() == HRESULT::from_win32(code.0)
}

fn millis(d: Duration) -> u32 {
    u32::try_from(d.as_millis()).map_or(INFINITE - 1, |m| m.min(INFINITE - 1))
}

/// An event of Windows', set by any thread.
pub struct Signal(OwnedHandle);

impl Signal {
    /// One that stays set until it is looked at (`manual`: until the next
    /// read or write begins).
    fn new(manual: bool) -> Io<Self> {
        // SAFETY: a new event without a name; the handle is ours.
        unsafe {
            let event = CreateEventW(None, manual, false, None).map_err(io)?;
            Ok(Self(OwnedHandle::from_raw_handle(event.0)))
        }
    }

    pub fn waker() -> Io<Self> {
        Self::new(false)
    }

    pub fn set(&self) {
        // SAFETY: a live event of ours.
        let _ = unsafe { SetEvent(self.raw()) };
    }

    /// Waits for it, `for_` at most (none: as long as it takes); whether it
    /// was set.
    pub fn wait(&self, for_: Option<Duration>) -> bool {
        // SAFETY: a live event of ours.
        unsafe { WaitForSingleObject(self.raw(), for_.map_or(INFINITE, millis)) == WAIT_OBJECT_0 }
    }

    fn raw(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

/// What ended a wait.
#[derive(Debug, PartialEq, Eq)]
pub enum Woken {
    /// This came over the pipe.
    Bytes(Vec<u8>),
    /// The signal was set.
    Signal,
    /// Neither, for as long as was asked.
    Time,
}

/// A read or a write under way: Windows writes into it until it is done,
/// so it stays where it is.
struct Work {
    over: OVERLAPPED,
    done: Signal,
    bytes: Vec<u8>,
}

impl Work {
    fn new(bytes: Vec<u8>) -> Io<Box<Self>> {
        let done = Signal::new(true)?;
        let over = OVERLAPPED {
            hEvent: done.raw(),
            ..Default::default()
        };
        Ok(Box::new(Self { over, done, bytes }))
    }
}

/// An open pipe.
pub struct Pipe {
    handle: OwnedHandle,
    reading: Box<Work>,
    pending: bool,
}

/// Whether a pipe of this name is there (a look, no connection).
pub fn there(name: &str) -> bool {
    // SAFETY: a plain query; it returns at once when there is none.
    unsafe { WaitNamedPipeW(&HSTRING::from(name), 1) }.as_bool()
}

/// Whether whoever made the pipe runs in VANTA's own session: the names are
/// everyone's on this PC, and what signs the user in is not for another
/// person's program.
fn ours(pipe: HANDLE) -> bool {
    let (mut theirs, mut mine) = (0u32, 0u32);
    // SAFETY: plain queries of a live pipe and of this process.
    unsafe {
        GetNamedPipeServerSessionId(pipe, &mut theirs).is_ok()
            && ProcessIdToSessionId(std::process::id(), &mut mine).is_ok()
            && theirs == mine
    }
}

impl Pipe {
    /// The pipe `name`; none when there is no such pipe, or it is another
    /// person's.
    pub fn open(name: &str) -> Option<Self> {
        let name = HSTRING::from(name);
        let open = || {
            // SAFETY: opens an existing pipe. Whoever made it learns who
            // VANTA runs as and cannot act as it.
            unsafe {
                CreateFileW(
                    &name,
                    GENERIC_READ.0 | GENERIC_WRITE.0,
                    FILE_SHARE_NONE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    None,
                )
            }
        };
        let handle = match open() {
            Err(e) if is(&e, ERROR_PIPE_BUSY) => {
                // SAFETY: as in `there`.
                let _ = unsafe { WaitNamedPipeW(&name, millis(BUSY)) };
                open()
            }
            other => other,
        };
        let handle = handle.ok()?;
        // SAFETY: the handle was just opened for us.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        if !ours(HANDLE(handle.as_raw_handle())) {
            return None;
        }
        Self::of(handle).ok()
    }

    /// The pipe behind `handle`, opened for overlapped work.
    pub fn of(handle: OwnedHandle) -> Io<Self> {
        Ok(Self {
            handle,
            reading: Work::new(vec![0; 16 * 1024])?,
            pending: false,
        })
    }

    fn raw(&self) -> HANDLE {
        HANDLE(self.handle.as_raw_handle())
    }

    /// What comes first: `signal`, bytes, or `for_` passing (none: no end).
    /// The signal is seen also while there is always more to read.
    pub fn wait(&mut self, signal: &Signal, for_: Option<Duration>) -> Io<Woken> {
        if !self.pending {
            let (pipe, work) = (self.raw(), &mut *self.reading);
            // SAFETY: the buffer and the OVERLAPPED are boxed and stay until
            // the read is done or taken back (`Drop`).
            let begun =
                unsafe { ReadFile(pipe, Some(&mut work.bytes), None, Some(&mut work.over)) };
            match begun {
                Ok(()) => {}
                Err(e) if is(&e, ERROR_IO_PENDING) || is(&e, ERROR_MORE_DATA) => {}
                Err(e) => return Err(io(e)),
            }
            self.pending = true;
        }
        let both = [signal.raw(), self.reading.done.raw()];
        // SAFETY: two live events of ours.
        let woken = unsafe { WaitForMultipleObjects(&both, false, for_.map_or(INFINITE, millis)) };
        if woken == WAIT_TIMEOUT {
            return Ok(Woken::Time);
        }
        if woken == WAIT_OBJECT_0 {
            return Ok(Woken::Signal);
        }
        if woken.0 == WAIT_OBJECT_0.0 + 1 {
            self.pending = false;
            let mut n = 0u32;
            // SAFETY: the read is done: its count is read.
            let read =
                unsafe { GetOverlappedResult(self.raw(), &self.reading.over, &mut n, false) };
            return match read {
                Err(e) if !is(&e, ERROR_MORE_DATA) => Err(io(e)),
                _ => Ok(Woken::Bytes(self.reading.bytes[..n as usize].to_vec())),
            };
        }
        Err(std::io::Error::last_os_error())
    }

    /// Writes all of `bytes`.
    pub fn write(&mut self, bytes: Vec<u8>) -> Io<()> {
        let mut work = Work::new(bytes)?;
        let pipe = self.raw();
        // SAFETY: the bytes and the OVERLAPPED are boxed; this waits for the
        // write, or takes it back and waits for that.
        unsafe {
            match WriteFile(pipe, Some(&work.bytes), None, Some(&mut work.over)) {
                Ok(()) => {}
                Err(e) if is(&e, ERROR_IO_PENDING) => {
                    if !work.done.wait(Some(WRITE)) {
                        let _ = CancelIoEx(pipe, Some(&work.over));
                    }
                }
                Err(e) => return Err(io(e)),
            }
            let mut n = 0u32;
            GetOverlappedResult(pipe, &work.over, &mut n, true).map_err(io)?;
            if n as usize == work.bytes.len() {
                Ok(())
            } else {
                Err(std::io::ErrorKind::WriteZero.into())
            }
        }
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        if self.pending {
            let mut n = 0u32;
            // SAFETY: the read is taken back and waited for before its
            // buffer goes.
            unsafe {
                let _ = CancelIoEx(self.raw(), Some(&self.reading.over));
                let _ = GetOverlappedResult(self.raw(), &self.reading.over, &mut n, true);
            }
        }
    }
}
