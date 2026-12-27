//! The part with administrator rights. The window runs with the person's
//! own; for a VANTA for everyone it starts this program once more through
//! Windows' question (one for the whole install), and tells that one what
//! to do over a pipe of their own: a fixed set of jobs, no "run this".
//!
//! Each side makes sure of the other. The window takes only the process it
//! started; the worker, only a pipe that this same program made, whose
//! name was in what the person said yes to. The worker checks each job for
//! itself: what is put on the PC comes out of its own program, the folder
//! is one VANTA may have, and what is written in Windows is of the
//! elevated task's set (`vanta::elevated`).
//!
//! `#![allow(unsafe_code)]`: pipes, and starting a program through
//! Windows' question, have no safe wrapper.
#![allow(unsafe_code)]

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use vanta::elevated::{Exit, Operation};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_CANCELLED, ERROR_PIPE_CONNECTED, HANDLE};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetProcessId, WaitForSingleObject};
use windows::Win32::UI::Shell::{
    ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};

use crate::install::{self, Failure, Note, Pc, Step};
use crate::options::{self, Options};
use crate::payload::Payload;
use crate::processes;

/// The argument that starts the worker; the pipe's name follows.
pub const ARG: &str = "/work";

/// The longest line either side reads.
const LONGEST: u64 = 4 << 20;

/// What the worker is asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
enum Job {
    Install(Options),
    /// Ends what still runs of the VANTA on this PC, that for everyone or
    /// this person's.
    Stop(bool),
    /// Writes Windows back for the ledger; `user` as `vanta::elevated`
    /// wants it.
    Write {
        operations: Vec<Operation>,
        user: String,
    },
    /// Takes the VANTA on this PC off it, that for everyone or this
    /// person's.
    TakeOff(bool),
}

/// What it answers: steps as they start, then one of the others.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Said {
    Step(Step),
    Installed(Vec<Note>),
    Failed(Failure),
    /// Of a [`Job::Write`]: [`Exit`]'s code.
    Wrote(u32),
    /// Of a [`Job::Stop`] or [`Job::TakeOff`]: what did not go.
    Left(Vec<String>),
}

/// Does `job` here, with the rights this program has.
fn does(job: Job, on: &mut dyn FnMut(Step)) -> Said {
    match job {
        Job::Install(o) => {
            let failed = |why| {
                Said::Failed(Failure {
                    step: Step::Files,
                    why,
                    back: Vec::new(),
                    left: Vec::new(),
                })
            };
            let mut payload = match Payload::open() {
                Ok(p) => p,
                Err(why) => return failed(why),
            };
            match install::install(&Pc::here(o.everyone), &o, &mut payload, on) {
                Ok(notes) => Said::Installed(notes),
                Err(f) => Said::Failed(f),
            }
        }
        Job::Stop(everyone) => Said::Left(match options::found_for(everyone) {
            Some(f) => install::close(&Pc::here(f.everyone), &f.dir, f.everyone),
            None => Vec::new(),
        }),
        Job::Write { operations, user } => {
            Said::Wrote(vanta::elevated::perform(operations, &user) as u32)
        }
        Job::TakeOff(everyone) => Said::Left(match options::found_for(everyone) {
            Some(f) => install::take_off(&Pc::here(f.everyone), &f.dir, f.everyone, on),
            None => vec!["no VANTA here".to_owned()],
        }),
    }
}

/// Who does what needs rights: this program itself, or the one it started
/// with them.
pub enum Hands {
    Here,
    There(Line),
}

/// The pipe's two ways.
pub struct Line {
    read: BufReader<File>,
    write: File,
}

/// Why there are no hands with rights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum No {
    /// The person said no.
    Declined,
    Failed(String),
}

impl Line {
    fn new(file: File) -> std::io::Result<Line> {
        Ok(Line {
            read: BufReader::new(file.try_clone()?),
            write: file,
        })
    }

    fn say(&mut self, what: &impl Serialize) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(what)?;
        line.push(b'\n');
        self.write.write_all(&line)
    }

    /// The next thing said; none when the other side has gone.
    fn hear<T: serde::de::DeserializeOwned>(&mut self) -> std::io::Result<Option<T>> {
        let mut line = Vec::new();
        (&mut self.read)
            .take(LONGEST)
            .read_until(b'\n', &mut line)?;
        if line.pop() != Some(b'\n') {
            return Ok(None);
        }
        Ok(Some(serde_json::from_slice(&line)?))
    }
}

impl Hands {
    fn ask(&mut self, job: Job, on: &mut dyn FnMut(Step)) -> Result<Said, String> {
        match self {
            Hands::Here => Ok(does(job, on)),
            Hands::There(line) => {
                let gone = |e: Option<std::io::Error>| match e {
                    Some(e) => format!("the part with rights ended: {e}"),
                    None => "the part with rights ended".to_owned(),
                };
                line.say(&job).map_err(|e| gone(Some(e)))?;
                loop {
                    match line.hear::<Said>() {
                        Ok(Some(Said::Step(s))) => on(s),
                        Ok(Some(said)) => return Ok(said),
                        Ok(None) => return Err(gone(None)),
                        Err(e) => return Err(gone(Some(e))),
                    }
                }
            }
        }
    }

    pub fn install(&mut self, o: &Options, on: &mut dyn FnMut(Step)) -> Result<Vec<Note>, Failure> {
        let mut step = Step::Stop;
        let said = self.ask(Job::Install(o.clone()), &mut |s| {
            step = s;
            on(s);
        });
        let why = match said {
            Ok(Said::Installed(notes)) => return Ok(notes),
            Ok(Said::Failed(f)) => return Err(f),
            Ok(other) => format!("{other:?}"),
            Err(why) => why,
        };
        Err(Failure {
            step,
            why,
            back: Vec::new(),
            left: Vec::new(),
        })
    }

    pub fn stop(&mut self, everyone: bool) {
        let _ = self.ask(Job::Stop(everyone), &mut |_| {});
    }

    pub fn write(&mut self, operations: Vec<Operation>) -> Result<Exit, String> {
        let user = vanta::elevated::user_sid()
            .map(|s| vanta::elevated::hex(&s))
            .unwrap_or_default();
        match self.ask(Job::Write { operations, user }, &mut |_| {})? {
            Said::Wrote(code) => Exit::from_code(code).ok_or_else(|| format!("{code}")),
            other => Err(format!("{other:?}")),
        }
    }

    /// What did not go.
    pub fn take_off(&mut self, everyone: bool, on: &mut dyn FnMut(Step)) -> Vec<String> {
        match self.ask(Job::TakeOff(everyone), on) {
            Ok(Said::Left(left)) => left,
            Ok(other) => vec![format!("{other:?}")],
            Err(e) => vec![e],
        }
    }
}

/// The worker's whole life: `name` is the pipe's. The program's exit code.
pub fn serve(name: &str) -> i32 {
    if !vanta::elevation::is_elevated() {
        return Exit::NotElevated as i32;
    }
    let fits = name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit());
    if !fits {
        return Exit::Arguments as i32;
    }
    let Ok(pipe) = File::options()
        .read(true)
        .write(true)
        // The other side learns who this is, and may not act as it.
        .security_qos_flags(SECURITY_IDENTIFICATION.0)
        .open(path(name))
    else {
        return Exit::Unreadable as i32;
    };
    if !same_program(&pipe) {
        return Exit::OtherUser as i32;
    }
    let Ok(mut line) = Line::new(pipe) else {
        return Exit::Unreadable as i32;
    };
    // The window may end while a job runs: the job is ended first.
    while let Ok(Some(job)) = line.hear::<Job>() {
        let Ok(write) = line.write.try_clone() else {
            break;
        };
        let mut steps = write;
        let said = does(job, &mut |s| {
            if let Ok(mut text) = serde_json::to_vec(&Said::Step(s)) {
                text.push(b'\n');
                let _ = steps.write_all(&text);
            }
        });
        if line.say(&said).is_err() {
            break;
        }
    }
    Exit::Done as i32
}

/// Whether the pipe was made by this same program.
fn same_program(pipe: &File) -> bool {
    let mut id = 0u32;
    // SAFETY: a live pipe and an out-parameter.
    let asked = unsafe { GetNamedPipeServerProcessId(HANDLE(pipe.as_raw_handle()), &mut id) };
    let whole = |p: &Path| p.canonicalize().ok();
    asked.is_ok()
        && match (
            processes::program(id),
            processes::program(std::process::id()),
        ) {
            (Some(there), Some(here)) => {
                let (there, here) = (whole(&there), whole(&here));
                there.is_some() && there == here
            }
            _ => false,
        }
}

fn path(name: &str) -> String {
    format!(r"\\.\pipe\VANTA-Setup-{name}")
}

/// A pipe of a name nobody can guess, for one other process on this PC.
fn made() -> Result<(String, File), String> {
    let mut random = [0u8; 16];
    // SAFETY: the buffer is valid for the call.
    unsafe {
        windows::Win32::Security::Cryptography::BCryptGenRandom(
            None,
            &mut random,
            windows::Win32::Security::Cryptography::BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    }
    .ok()
    .map_err(|e| e.message())?;
    let name = vanta::elevated::hex(&random);
    // SAFETY: a NUL-terminated name; Windows' own rights for a pipe: this
    // person, the administrators, Windows. The handle has one owner.
    let pipe = unsafe {
        let handle = CreateNamedPipeW(
            &HSTRING::from(path(&name)),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            64 << 10,
            64 << 10,
            0,
            None,
        );
        if handle.is_invalid() {
            return Err(windows::core::Error::from_thread().message());
        }
        File::from_raw_handle(handle.0)
    };
    Ok((name, pipe))
}

/// Hands with administrator rights: this program's own when it has them,
/// else those of the one Windows starts when the person says yes. Blocks
/// while Windows asks.
pub fn with_rights() -> Result<Hands, No> {
    if vanta::elevation::is_elevated() {
        return Ok(Hands::Here);
    }
    let failed = |e: String| No::Failed(e);
    let (name, pipe) = made().map_err(failed)?;
    let exe = std::env::current_exe().map_err(|e| failed(e.to_string()))?;
    let worker = start(&exe, &format!("{ARG} {name}"))?;
    let pipe = connected(pipe, &name, &worker).map_err(failed)?;
    Line::new(pipe)
        .map(Hands::There)
        .map_err(|e| failed(e.to_string()))
}

/// Starts `exe` through Windows' question.
fn start(exe: &Path, args: &str) -> Result<OwnedHandle, No> {
    let (exe, args) = (HSTRING::from(exe.as_os_str()), HSTRING::from(args));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(args.as_ptr()),
        nShow: 0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call; the process's handle has one
    // owner.
    unsafe {
        if let Err(e) = ShellExecuteExW(&mut info) {
            return Err(if e.code() == ERROR_CANCELLED.to_hresult() {
                No::Declined
            } else {
                No::Failed(e.message())
            });
        }
        if info.hProcess.is_invalid() {
            return Err(No::Failed("no process".to_owned()));
        }
        Ok(OwnedHandle::from_raw_handle(info.hProcess.0))
    }
}

/// Waits until `worker` has opened the pipe `name`; an error when it ends
/// first, or when another process opened it.
fn connected(pipe: File, name: &str, worker: &OwnedHandle) -> Result<File, String> {
    let process = HANDLE(worker.as_raw_handle());
    let (tell, told) = channel();
    let waits = std::thread::spawn(move || {
        // SAFETY: a live pipe; the call returns once somebody opened it.
        let done = match unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) } {
            Err(e) if e.code() != ERROR_PIPE_CONNECTED.to_hresult() => Err(e.message()),
            _ => Ok(pipe),
        };
        let _ = tell.send(done);
    });
    let mut ended = false;
    let pipe = loop {
        match told.recv_timeout(Duration::from_millis(200)) {
            Ok(done) => break done?,
            Err(RecvTimeoutError::Disconnected) => return Err("no answer".to_owned()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        // SAFETY: a live process handle; asked without waiting.
        if !ended && unsafe { WaitForSingleObject(process, 0) }.0 == 0 {
            // Nobody will come: the wait is ended by coming oneself.
            ended = true;
            let _ = File::options().read(true).write(true).open(path(name));
        }
    };
    let _ = waits.join();
    let mut client = 0u32;
    // SAFETY: a live pipe, an out-parameter and a live process handle.
    let ours = unsafe {
        GetNamedPipeClientProcessId(HANDLE(pipe.as_raw_handle()), &mut client).is_ok()
            && client == GetProcessId(process)
    };
    if ended || !ours {
        return Err("the part with rights did not start".to_owned());
    }
    Ok(pipe)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_and_its_answers_cross_the_pipe() {
        let (name, pipe) = made().unwrap();
        let there = std::thread::spawn(move || {
            let pipe = File::options()
                .read(true)
                .write(true)
                .open(path(&name))
                .unwrap();
            assert!(same_program(&pipe), "this test made it");
            let mut line = Line::new(pipe).unwrap();
            let job: Job = line.hear().unwrap().unwrap();
            line.say(&Said::Step(Step::Stop)).unwrap();
            line.say(&Said::Step(Step::Files)).unwrap();
            line.say(&Said::Failed(Failure {
                step: Step::Files,
                why: "D: has too little room\nsecond line".into(),
                back: vec![crate::journal::Back::Files],
                left: vec![],
            }))
            .unwrap();
            assert_eq!(line.hear::<Job>().unwrap(), None, "then it ends");
            job
        });
        // SAFETY: a live pipe.
        let _ = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) };
        let mut hands = Hands::There(Line::new(pipe).unwrap());
        let o = Options::first(None);
        let mut heard = Vec::new();
        let failed = hands.install(&o, &mut |s| heard.push(s)).unwrap_err();
        assert_eq!(heard, [Step::Stop, Step::Files]);
        assert_eq!(failed.why, "D: has too little room\nsecond line");
        drop(hands);
        assert_eq!(there.join().unwrap(), Job::Install(o));
    }

    #[test]
    fn hands_that_go_away_are_a_failure_not_a_wait() {
        let (name, pipe) = made().unwrap();
        let there = std::thread::spawn(move || {
            drop(
                File::options()
                    .read(true)
                    .write(true)
                    .open(path(&name))
                    .unwrap(),
            );
        });
        // SAFETY: a live pipe.
        let _ = unsafe { ConnectNamedPipe(HANDLE(pipe.as_raw_handle()), None) };
        there.join().unwrap();
        let mut hands = Hands::There(Line::new(pipe).unwrap());
        let failed = hands
            .install(&Options::first(None), &mut |_| {})
            .unwrap_err();
        assert!(failed.why.starts_with("the part with rights ended"));
        assert_eq!(hands.take_off(false, &mut |_| {}).len(), 1);
    }

    #[test]
    fn a_worker_without_rights_or_with_a_wrong_name_does_nothing() {
        if !vanta::elevation::is_elevated() {
            assert_eq!(serve(&"0".repeat(32)), Exit::NotElevated as i32);
        } else {
            assert_eq!(serve("other"), Exit::Arguments as i32);
        }
    }

    #[test]
    fn a_pipe_s_name_is_nobody_else_s() {
        let (a, _pipe) = made().unwrap();
        let (b, _other) = made().unwrap();
        assert!(a.len() == 32 && a != b);
    }
}
