//! What the tray's thread waits for: what the bar asks of it, and Windows'
//! events of the hidden taskbar's windows. The events are out of context: no
//! code of ours runs in Explorer, and they come through the thread's message
//! queue.
//!
//! An icon that comes or goes changes the width of the taskbar's older
//! notification area (`TrayNotifyWnd`), which Explorer still keeps in step
//! with the one it draws. Its events come with the change, a moment before
//! the new icon can be read, so the taskbar is read once it is quiet
//! ([`SETTLE`]), and a second time when nothing new was there yet
//! ([`Inbox::look_again`]). One that comes to the hidden icons' box or goes
//! from it changes the size of the box, a popup of the taskbar's thread,
//! while it is closed too; where others stay in it, it may not, and whoever
//! shows them asks again ([`super::Watch::refresh`]).
use super::Command;
use std::cell::Cell;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::w;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND},
    System::Threading::{CreateEventW, SetEvent, INFINITE},
    UI::{
        Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK},
        WindowsAndMessaging::{
            DispatchMessageW, FindWindowExW, GetWindowThreadProcessId, MsgWaitForMultipleObjectsEx,
            PeekMessageW, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_REORDER, MSG,
            MWMO_INPUTAVAILABLE, OBJID_CLIENT, OBJID_WINDOW, PM_REMOVE, QS_ALLINPUT,
            WINEVENT_OUTOFCONTEXT,
        },
    },
};

/// How long the taskbar's windows are quiet before they are read.
const SETTLE: Duration = Duration::from_millis(250);
/// How long a taskbar that is never quiet is waited for.
const AT_MOST: Duration = Duration::from_secs(1);
/// When it is read again after a change that did not show.
const AGAIN: Duration = Duration::from_secs(1);

/// The taskbar's events not read for yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Heard {
    first: Instant,
    last: Instant,
}

impl Heard {
    fn again(before: Option<Self>, now: Instant) -> Self {
        Self {
            first: before.map_or(now, |h| h.first),
            last: now,
        }
    }

    fn due(self) -> Instant {
        (self.last + SETTLE).min(self.first + AT_MOST)
    }
}

/// The windows the events are of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Windows {
    taskbar: isize,
    /// Its older notification area; 0: this taskbar has none.
    area: isize,
}

impl Windows {
    /// Whether an event says that the notification area may show something
    /// else; `popup`: whether a window is one of the taskbar's popups.
    fn tell(
        self,
        event: u32,
        window: isize,
        object: i32,
        popup: impl FnOnce(isize) -> bool,
    ) -> bool {
        window != 0
            && match event {
                EVENT_OBJECT_REORDER => window == self.taskbar && object == OBJID_CLIENT.0,
                EVENT_OBJECT_LOCATIONCHANGE => {
                    object == OBJID_WINDOW.0
                        && window != self.taskbar
                        && (window == self.area || popup(window))
                }
                _ => false,
            }
    }
}

thread_local! {
    static HEARD: Cell<Option<Heard>> = const { Cell::new(None) };
    static WINDOWS: Cell<Windows> = const { Cell::new(Windows { taskbar: 0, area: 0 }) };
}

/// An event object of Windows', closed with the last that has it.
struct Wake(HANDLE);
// SAFETY: a handle of the process, which any thread may signal or wait on.
unsafe impl Send for Wake {}
// SAFETY: as above.
unsafe impl Sync for Wake {}
impl Drop for Wake {
    fn drop(&mut self) {
        // SAFETY: made in `new`, closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub(super) struct Sender {
    commands: SyncSender<Command>,
    wake: Arc<Wake>,
}

pub(super) struct Inbox {
    commands: Receiver<Command>,
    wake: Arc<Wake>,
    again: Cell<Option<Instant>>,
}

pub(super) fn new() -> windows::core::Result<(Sender, Inbox)> {
    // SAFETY: an auto-reset event of no name, closed by `Wake`.
    let wake = Arc::new(Wake(unsafe { CreateEventW(None, false, false, None) }?));
    let (sender, receiver) = mpsc::sync_channel(16);
    let sender = Sender {
        commands: sender,
        wake: wake.clone(),
    };
    let inbox = Inbox {
        commands: receiver,
        wake,
        again: Cell::new(None),
    };
    Ok((sender, inbox))
}

impl Sender {
    /// Never waits; whether it was taken.
    pub fn send(&self, command: Command) -> bool {
        let taken = self.commands.try_send(command).is_ok();
        // SAFETY: the event lives with `self`.
        unsafe {
            let _ = SetEvent(self.wake.0);
        }
        taken
    }
}

impl Inbox {
    /// Reads the taskbar once more in a while, whether it tells of a
    /// change or not.
    pub fn look_again(&self) {
        self.again.set(Some(Instant::now() + AGAIN));
    }

    /// The next command, waited for `limit` at most; [`Command::Changed`]
    /// where the taskbar tells of a change.
    pub fn wait(&self, limit: Option<Duration>) -> Result<Command, RecvTimeoutError> {
        let until = limit.map(|l| Instant::now() + l);
        loop {
            serve();
            match self.commands.try_recv() {
                Ok(command) => return Ok(command),
                Err(TryRecvError::Disconnected) => return Err(RecvTimeoutError::Disconnected),
                Err(TryRecvError::Empty) => {}
            }
            let now = Instant::now();
            let due = HEARD.get().map(Heard::due);
            if due.is_some_and(|due| now >= due) {
                HEARD.set(None);
                self.again.set(None);
                return Ok(Command::Changed);
            }
            let again = self.again.get();
            if again.is_some_and(|again| now >= again) {
                self.again.set(None);
                return Ok(Command::Refresh);
            }
            if until.is_some_and(|until| now >= until) {
                return Err(RecvTimeoutError::Timeout);
            }
            let next = due.into_iter().chain(again).chain(until).min();
            let wait = next.map_or(INFINITE, |next| {
                // Up to the next whole millisecond: no turn too early.
                (next - now).as_millis() as u32 + 1
            });
            // SAFETY: the event lives with `self`; this thread's own queue.
            unsafe {
                MsgWaitForMultipleObjectsEx(
                    Some(&[self.wake.0]),
                    wait,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
        }
    }
}

/// Lets this thread's messages through, Windows' events among them.
fn serve() {
    let mut message = MSG::default();
    // SAFETY: this thread's own messages.
    unsafe {
        while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

/// Windows' events of a taskbar's windows, heard on this thread while it
/// lives.
pub(super) struct Events(HWINEVENTHOOK);

impl Events {
    pub fn of(taskbar: HWND) -> windows::core::Result<Self> {
        let mut process = 0;
        // SAFETY: a question about a window; an out pointer.
        let thread = unsafe { GetWindowThreadProcessId(taskbar, Some(&mut process)) };
        if thread == 0 {
            return Err(windows::core::Error::from_thread());
        }
        // SAFETY: `on_event` is a plain function; undone in `Drop`, on this
        // thread.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_REORDER,
                EVENT_OBJECT_LOCATIONCHANGE,
                None,
                Some(on_event),
                process,
                thread,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            return Err(windows::core::Error::from_thread());
        }
        // SAFETY: a question about the taskbar's child windows.
        let area = unsafe { FindWindowExW(Some(taskbar), None, w!("TrayNotifyWnd"), None) };
        WINDOWS.set(Windows {
            taskbar: taskbar.0 as isize,
            area: area.map_or(0, |a| a.0 as isize),
        });
        Ok(Self(hook))
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        // SAFETY: our own hook, undone once.
        unsafe {
            let _ = UnhookWinEvent(self.0);
        }
        WINDOWS.set(Windows::default());
    }
}

unsafe extern "system" fn on_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    let popup =
        |window: isize| crate::tracker::class_name(HWND(window as _)) == "Xaml_WindowedPopupClass";
    if WINDOWS.get().tell(event, window.0 as isize, object, popup) {
        HEARD.set(Some(Heard::again(HEARD.get(), Instant::now())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_taskbar_is_read_once_it_is_quiet_and_within_a_second() {
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let mut heard = Heard::again(None, start);
        assert_eq!(heard.due(), ms(250));
        heard = Heard::again(Some(heard), ms(200));
        assert_eq!(heard.due(), ms(450), "each event waits anew");
        heard = Heard::again(Some(heard), ms(990));
        assert_eq!(heard.due(), ms(1000), "but not for ever");
    }

    /// What Explorer raised in Windows 11 26H2 when an icon came and went, on
    /// the taskbar and in the box (10).
    #[test]
    fn only_what_may_change_the_icons_is_listened_to() {
        let of = Windows {
            taskbar: 7,
            area: 8,
        };
        let popup = |window| window == 10;
        assert!(of.tell(EVENT_OBJECT_REORDER, 7, OBJID_CLIENT.0, popup));
        assert!(of.tell(EVENT_OBJECT_LOCATIONCHANGE, 8, OBJID_WINDOW.0, popup));
        assert!(of.tell(EVENT_OBJECT_LOCATIONCHANGE, 10, OBJID_WINDOW.0, popup));
        // The taskbar as it slides in and out, and another window.
        assert!(!of.tell(EVENT_OBJECT_LOCATIONCHANGE, 7, OBJID_WINDOW.0, popup));
        assert!(!of.tell(EVENT_OBJECT_LOCATIONCHANGE, 9, OBJID_WINDOW.0, popup));
        // A taskbar without the older area, and an event of no window.
        let none = Windows {
            taskbar: 7,
            area: 0,
        };
        assert!(!none.tell(EVENT_OBJECT_LOCATIONCHANGE, 0, OBJID_WINDOW.0, popup));
    }

    #[test]
    fn a_command_and_an_event_end_the_wait_and_a_limit_does() {
        let (sender, inbox) = new().unwrap();
        assert!(matches!(
            inbox.wait(Some(Duration::from_millis(10))),
            Err(RecvTimeoutError::Timeout)
        ));
        // From another thread, while it waits without a limit.
        let other = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            assert!(sender.send(Command::Invoke(7, false)));
            sender
        });
        assert!(matches!(inbox.wait(None), Ok(Command::Invoke(7, false))));
        let sender = other.join().unwrap();
        // The taskbar changed: read when it is quiet.
        let start = Instant::now();
        HEARD.set(Some(Heard::again(None, start)));
        assert!(matches!(inbox.wait(None), Ok(Command::Changed)));
        assert!(start.elapsed() >= SETTLE);
        assert_eq!(HEARD.get(), None);
        // Nothing new showed: read once more.
        inbox.look_again();
        assert!(matches!(inbox.wait(None), Ok(Command::Refresh)));
        assert!(start.elapsed() >= SETTLE + AGAIN);
        drop(sender);
        assert!(matches!(
            inbox.wait(None),
            Err(RecvTimeoutError::Disconnected)
        ));
    }
}
