//! How many notifications Windows keeps in its notification center, for the
//! bar's bell (`04` S1.6). A port of Muelle 0.1.34's
//! `crates/muelle-shell/src/app_badges.rs` (MIT), counting notifications
//! where Muelle reads app badges.
//!
//! Windows has no API to read it, so the database is read as the taskbar's
//! own data: read-only, with the SQLite library Windows ships
//! (`winsqlite3.dll`), only how many rows there are (never what they say).
//! A background thread asks once a second whether anything was written
//! (`PRAGMA data_version`, a few microseconds) and counts again only then.
//! If the database cannot be read (another Windows version, a schema
//! change), the bell shows no count.
#![allow(unsafe_code)]

use std::{
    ffi::{c_char, c_int, c_void, CString},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{self, RecvTimeoutError},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use windows::{
    core::{w, PCSTR},
    Win32::{
        Foundation::{HMODULE, HWND, LPARAM, WPARAM},
        System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32},
        UI::WindowsAndMessaging::PostMessageW,
    },
};

/// How often the thread asks whether the database changed.
const CHECK_EVERY: Duration = Duration::from_secs(1);

/// No count read yet, or none can be.
const UNKNOWN: u32 = u32::MAX;

/// The text in the bell's badge: the count, or `99+`; nothing for none.
#[must_use]
pub fn text(count: u32) -> String {
    match count {
        0 => String::new(),
        100.. => "99+".to_owned(),
        count => count.to_string(),
    }
}

/// Counts the notifications in the background; tells `window` with
/// `message` whenever their number changes.
pub struct Watch {
    count: Arc<AtomicU32>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Watch {
    /// `None` when the database cannot be read here.
    #[must_use]
    pub fn start(window: HWND, message: u32) -> Option<Self> {
        let path = database_path()?;
        let count = Arc::new(AtomicU32::new(UNKNOWN));
        let shared = Arc::clone(&count);
        let (stop, stopped) = mpsc::channel();
        let (ready, opened) = mpsc::channel();
        let window = window.0 as isize;
        let thread = thread::Builder::new()
            .name("vanta-notifications".into())
            .spawn(move || {
                let Some(database) = Database::open(&path) else {
                    let _ = ready.send(false);
                    return;
                };
                let _ = ready.send(true);
                let mut version = None;
                loop {
                    let now = database.data_version();
                    if now.is_some() && now != version {
                        version = now;
                        if let Some(read) = database.count() {
                            if shared.swap(read, Ordering::AcqRel) != read {
                                // SAFETY: Posts a message with no data to the bar's window.
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(HWND(window as *mut _)),
                                        message,
                                        WPARAM(0),
                                        LPARAM(0),
                                    );
                                }
                            }
                        }
                    }
                    match stopped.recv_timeout(CHECK_EVERY) {
                        Err(RecvTimeoutError::Timeout) => {}
                        _ => return,
                    }
                }
            })
            .ok()?;
        if opened.recv().unwrap_or(false) {
            Some(Self {
                count,
                stop: Some(stop),
                thread: Some(thread),
            })
        } else {
            let _ = thread.join();
            None
        }
    }

    /// How many notifications the notification center holds, once read.
    #[must_use]
    pub fn count(&self) -> Option<u32> {
        Some(self.count.load(Ordering::Acquire)).filter(|&count| count != UNKNOWN)
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // Ends the wait at once.
        drop(self.stop.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn database_path() -> Option<String> {
    let local = std::env::var("LOCALAPPDATA").ok()?;
    Some(format!(
        r"{local}\Microsoft\Windows\Notifications\wpndatabase.db"
    ))
}

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 0x01;
const SQLITE_OPEN_URI: c_int = 0x40;
const SQLITE_OPEN_NOMUTEX: c_int = 0x8000;

/// What `GetProcAddress` gives, before it is cast to the real signature.
type Symbol = unsafe extern "system" fn() -> isize;
type OpenV2 =
    unsafe extern "system" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int;
type PrepareV2 = unsafe extern "system" fn(
    *mut c_void,
    *const c_char,
    c_int,
    *mut *mut c_void,
    *mut *const c_char,
) -> c_int;
type Step = unsafe extern "system" fn(*mut c_void) -> c_int;
type ColumnInt64 = unsafe extern "system" fn(*mut c_void, c_int) -> i64;
type Finalize = unsafe extern "system" fn(*mut c_void) -> c_int;
type Close = unsafe extern "system" fn(*mut c_void) -> c_int;
type BusyTimeout = unsafe extern "system" fn(*mut c_void, c_int) -> c_int;

/// The few calls of Windows' SQLite this needs.
struct Sqlite {
    open_v2: OpenV2,
    prepare_v2: PrepareV2,
    step: Step,
    column_int64: ColumnInt64,
    finalize: Finalize,
    close: Close,
    busy_timeout: BusyTimeout,
}

impl Sqlite {
    fn load() -> Option<Self> {
        // SAFETY: Loads a library from System32 only; each symbol is cast to
        // the signature SQLite documents for it.
        unsafe {
            let library: HMODULE =
                LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let symbol = |name: &[u8]| GetProcAddress(library, PCSTR(name.as_ptr()));
            Some(Self {
                open_v2: std::mem::transmute::<Symbol, OpenV2>(symbol(b"sqlite3_open_v2\0")?),
                prepare_v2: std::mem::transmute::<Symbol, PrepareV2>(symbol(
                    b"sqlite3_prepare_v2\0",
                )?),
                step: std::mem::transmute::<Symbol, Step>(symbol(b"sqlite3_step\0")?),
                column_int64: std::mem::transmute::<Symbol, ColumnInt64>(symbol(
                    b"sqlite3_column_int64\0",
                )?),
                finalize: std::mem::transmute::<Symbol, Finalize>(symbol(b"sqlite3_finalize\0")?),
                close: std::mem::transmute::<Symbol, Close>(symbol(b"sqlite3_close\0")?),
                busy_timeout: std::mem::transmute::<Symbol, BusyTimeout>(symbol(
                    b"sqlite3_busy_timeout\0",
                )?),
            })
        }
    }
}

/// A read-only connection to the notification database.
struct Database {
    sqlite: Sqlite,
    connection: *mut c_void,
}

/// The database at `path` for SQLite, read only: a folder's name may hold
/// what a URI ends at.
fn uri(path: &str) -> String {
    let path = path
        .replace('%', "%25")
        .replace('?', "%3f")
        .replace('#', "%23")
        .replace('\\', "/");
    format!("file:{path}?mode=ro")
}

impl Database {
    fn open(path: &str) -> Option<Self> {
        let sqlite = Sqlite::load()?;
        let uri = CString::new(uri(path)).ok()?;
        let mut connection = std::ptr::null_mut();
        // SAFETY: The URI is a valid C string; the connection is closed in Drop.
        let result = unsafe {
            (sqlite.open_v2)(
                uri.as_ptr(),
                &mut connection,
                SQLITE_OPEN_READONLY | SQLITE_OPEN_URI | SQLITE_OPEN_NOMUTEX,
                std::ptr::null(),
            )
        };
        let database = Self { sqlite, connection };
        if result != SQLITE_OK || connection.is_null() {
            return None;
        }
        // SAFETY: A live connection. The service may hold a write briefly.
        unsafe { (database.sqlite.busy_timeout)(database.connection, 200) };
        // Only a database with the expected tables is read at all.
        database.count()?;
        Some(database)
    }

    /// Runs `sql`, calling `row` for each result row.
    fn query(&self, sql: &str, mut row: impl FnMut(&Self, *mut c_void)) -> Option<()> {
        let sql = CString::new(sql).ok()?;
        let mut statement = std::ptr::null_mut();
        // SAFETY: A live connection and a valid statement, finalized below.
        unsafe {
            if (self.sqlite.prepare_v2)(
                self.connection,
                sql.as_ptr(),
                -1,
                &mut statement,
                std::ptr::null_mut(),
            ) != SQLITE_OK
            {
                return None;
            }
            while (self.sqlite.step)(statement) == SQLITE_ROW {
                row(self, statement);
            }
            (self.sqlite.finalize)(statement);
        }
        Some(())
    }

    /// Changes whenever another process writes to the database.
    fn data_version(&self) -> Option<i64> {
        let mut version = None;
        self.query("PRAGMA data_version", |database, statement| {
            // SAFETY: Column 0 of the current row.
            version = Some(unsafe { (database.sqlite.column_int64)(statement, 0) });
        })?;
        version
    }

    /// How many notifications the notification center holds: the rows of
    /// type `toast` (tiles and badges are other types).
    fn count(&self) -> Option<u32> {
        let mut count = None;
        self.query(
            "SELECT COUNT(*) FROM Notification WHERE Type = 'toast'",
            |database, statement| {
                // SAFETY: Column 0 of the current row.
                let read = unsafe { (database.sqlite.column_int64)(statement, 0) };
                count = Some(u32::try_from(read).unwrap_or(0).min(UNKNOWN - 1));
            },
        )?;
        count
    }
}

impl Drop for Database {
    fn drop(&mut self) {
        // SAFETY: Our own connection, closed once.
        unsafe { (self.sqlite.close)(self.connection) };
    }
}

// SAFETY: The connection is used only by the thread that owns the Database.
unsafe impl Send for Database {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_badge_shows_the_count_up_to_ninety_nine() {
        assert_eq!(text(0), "");
        assert_eq!(text(7), "7");
        assert_eq!(text(99), "99");
        assert_eq!(text(100), "99+");
        assert_eq!(text(4000), "99+");
    }

    /// Reads this machine's notification database, read-only. Prints only
    /// how many notifications there are, never whose or what they say.
    #[test]
    #[ignore = "reads the local Windows notification database"]
    fn the_notification_database_reads_here() -> Result<(), &'static str> {
        let path = database_path().ok_or("LOCALAPPDATA")?;
        let database = Database::open(&path).ok_or("unreadable database")?;
        assert!(database.data_version().is_some());
        println!("notifications: {:?}", database.count());
        Ok(())
    }
}
