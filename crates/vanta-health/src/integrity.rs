//! System integrity (`07` P7): Windows' build and the updates waiting,
//! what waits for a restart, when Windows last started and how, the drive
//! and hardware errors Windows logged in the last 30 days, and the devices
//! Device Manager marks with a problem.
//!
//! All of it is read without rights, from what Windows itself keeps: the
//! build in the registry, the updates from Windows Update's own last search
//! (its cached result: nothing is asked of the network), the restart flags
//! Windows' servicing and Windows Update set, the start and error events
//! from the System log (read as XML, [`parse_event`]), and each device's
//! problem code from the configuration manager, as Device Manager shows
//! it.

use std::collections::BTreeMap;

/// The last 30 days, in seconds.
pub const MONTH: i64 = 30 * 24 * 3600;

/// Windows' version, as Settings > System > About writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Build {
    /// "26H2".
    pub version: String,
    /// The OS build: 26300.
    pub build: u32,
    /// Its revision: 10251 (26300.10251).
    pub revision: u32,
    /// "Core" (Home), "Professional"…
    pub edition: String,
}

impl Build {
    /// Windows 11 keeps Windows 10's product name in the registry; its
    /// builds start at 22000.
    pub fn windows_11(&self) -> bool {
        self.build >= 22_000
    }
}

/// The updates Windows Update found and has not installed, as its last
/// search left them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Updates {
    /// The updates Windows installs, by title.
    pub waiting: Vec<String>,
    /// The ones it leaves to the person: drivers it does not choose
    /// itself, and previews (Settings lists them under Optional updates).
    pub optional: Vec<String>,
    /// When Windows Update last searched (seconds since 1970).
    pub checked: Option<i64>,
}

/// Why Windows waits for a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Restart {
    /// Windows Update installed something that a restart completes.
    WindowsUpdate,
    /// Windows' component servicing (updates, features) waits for one.
    Servicing,
    /// Programs left this many files to replace or delete at the restart.
    Files(u32),
}

/// How Windows started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Boot {
    /// From nothing: a restart, or a shutdown without fast startup.
    Full,
    /// Fast startup: the kernel's session saved at shutdown, read back.
    Fast,
    /// Out of hibernation.
    Hibernation,
}

impl Boot {
    /// The Kernel-Boot event 27's `BootType`.
    pub fn from_type(t: u32) -> Option<Boot> {
        match t {
            0 => Some(Boot::Full),
            1 => Some(Boot::Fast),
            2 => Some(Boot::Hibernation),
            _ => None,
        }
    }
}

/// One event of the System log, as read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Event {
    pub provider: String,
    pub id: u32,
    /// 1 critical, 2 error, 3 warning, 4 information.
    pub level: u8,
    /// Seconds since 1970.
    pub at: i64,
    /// Its EventData, name by name.
    pub data: BTreeMap<String, String>,
}

/// What a drive error was, as its event says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DriveError {
    /// A block that could not be read or written (disk 7).
    BadBlock,
    /// The drive predicts it will fail (disk 52).
    Failing,
    /// The drive's controller reported an error (disk 11).
    Controller,
    /// A paging read or write failed (disk 51).
    Paging,
    /// A read or write had to be tried again (disk 153).
    Retried,
    /// The drive stopped answering and was reset (storage drivers' 129).
    Reset,
    /// The file system found damage (NTFS 55, 98, 137, 140).
    FileSystem,
    /// Another error or warning of the drive's drivers.
    Other,
}

/// The providers whose errors and warnings are drive errors: the disk
/// class driver, NTFS, the volume manager and the storage controllers'
/// drivers Windows ships.
pub const DRIVE_PROVIDERS: [&str; 9] = [
    "disk",
    "Ntfs",
    "Microsoft-Windows-Ntfs",
    "volmgr",
    "stornvme",
    "storahci",
    "iaStorAC",
    "iaStorVD",
    "Microsoft-Windows-StorPort",
];

/// The hardware's own error reports (Windows Hardware Error Architecture).
pub const WHEA: &str = "Microsoft-Windows-WHEA-Logger";

/// A drive error's kind, or none when the event is not one.
pub fn drive_error(e: &Event) -> Option<DriveError> {
    if !(1..=3).contains(&e.level) || !DRIVE_PROVIDERS.contains(&e.provider.as_str()) {
        return None;
    }
    let ntfs = e.provider == "Ntfs" || e.provider == "Microsoft-Windows-Ntfs";
    Some(match (e.provider.as_str(), e.id) {
        ("disk", 7) => DriveError::BadBlock,
        ("disk", 52) => DriveError::Failing,
        ("disk", 11) => DriveError::Controller,
        ("disk", 51) => DriveError::Paging,
        ("disk", 153) => DriveError::Retried,
        (_, 55 | 98 | 137 | 140) if ntfs => DriveError::FileSystem,
        (p, 129) if p != "disk" && !ntfs => DriveError::Reset,
        _ => DriveError::Other,
    })
}

/// The errors of the last 30 days.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Errors {
    /// Drive errors by kind.
    pub drives: BTreeMap<DriveError, u32>,
    /// The latest drive error (seconds since 1970).
    pub last_drive: Option<i64>,
    /// Hardware errors the hardware corrected (WHEA warnings).
    pub corrected: u32,
    /// Hardware errors it did not (WHEA errors and critical ones).
    pub uncorrected: u32,
    pub last_hardware: Option<i64>,
    /// The System log's oldest event, when it is younger than 30 days
    /// (the log holds less).
    pub log_from: Option<i64>,
}

impl Errors {
    /// Counts the events read for the last 30 days, as of `now`.
    pub fn of(events: &[Event], oldest: Option<i64>, now: i64) -> Errors {
        let mut e = Errors {
            log_from: oldest.filter(|o| *o > now - MONTH),
            ..Errors::default()
        };
        for ev in events.iter().filter(|ev| ev.at >= now - MONTH) {
            if let Some(kind) = drive_error(ev) {
                *e.drives.entry(kind).or_default() += 1;
                e.last_drive = e.last_drive.max(Some(ev.at));
            } else if ev.provider == WHEA && (1..=3).contains(&ev.level) {
                if ev.level == 3 {
                    e.corrected += 1;
                } else {
                    e.uncorrected += 1;
                }
                e.last_hardware = e.last_hardware.max(Some(ev.at));
            }
        }
        e
    }

    pub fn drive_count(&self) -> u32 {
        self.drives.values().sum()
    }
}

/// A device Device Manager marks with a problem.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// Its name, as Device Manager shows it; empty when it has none.
    pub name: String,
    /// Device Manager's code ("Code 43").
    pub code: u32,
}

/// When Windows last started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Start {
    pub at: i64,
    pub how: Boot,
}

/// What the System integrity card shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Integrity {
    pub build: Option<Build>,
    pub updates: Option<Updates>,
    pub restart: Vec<Restart>,
    /// The latest start, of any kind.
    pub last_start: Option<Start>,
    /// The last full start, from which Task Manager counts its up time.
    pub up_since: Option<i64>,
    pub errors: Option<Errors>,
    pub devices: Option<Vec<Problem>>,
}

/// "2026-12-20T06:12:21.5000000Z" (an event's `SystemTime`, UTC) in
/// seconds since 1970.
pub fn system_time(s: &str) -> Option<i64> {
    let s = s.strip_suffix('Z').unwrap_or(s);
    let (date, time) = s.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.split('.').next()?;
    let mut t = time.splitn(3, ':').map(|p| p.parse::<i64>().ok());
    let (h, min, sec) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h > 23 || min > 59 || sec > 60 {
        return None;
    }
    Some(days_from_civil(y, m, day) * 86_400 + h * 3600 + min * 60 + sec)
}

/// Days since 1970-01-01 of a proleptic Gregorian date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// An OLE automation date (days since 1899-12-30, as Windows Update gives
/// its dates, UTC) in seconds since 1970.
pub fn ole_date(days: f64) -> Option<i64> {
    // Windows Update gives 0 for never.
    (days > 1.0).then(|| ((days - 25_569.0) * 86_400.0).round() as i64)
}

/// One event of the System log, from the XML Windows renders it as.
pub fn parse_event(xml: &str) -> Option<Event> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let event = doc.root_element();
    let system = event.children().find(|n| n.has_tag_name("System"))?;
    let child = |name: &str| system.children().find(|n| n.has_tag_name(name));
    let provider = child("Provider")?.attribute("Name")?.to_owned();
    let id = child("EventID")?.text()?.trim().parse().ok()?;
    let level = child("Level")
        .and_then(|n| n.text())
        .and_then(|t| t.trim().parse().ok())
        .unwrap_or(0);
    let at = system_time(child("TimeCreated")?.attribute("SystemTime")?)?;
    let mut data = BTreeMap::new();
    if let Some(d) = event.children().find(|n| n.has_tag_name("EventData")) {
        for n in d.children().filter(|n| n.has_tag_name("Data")) {
            if let Some(name) = n.attribute("Name") {
                data.insert(name.to_owned(), n.text().unwrap_or_default().to_owned());
            }
        }
    }
    Some(Event {
        provider,
        id,
        level,
        at,
        data,
    })
}

/// The latest start of the Kernel-Boot events 27 read (newest first).
pub fn last_start(events: &[Event]) -> Option<Start> {
    events
        .iter()
        .filter(|e| e.provider == "Microsoft-Windows-Kernel-Boot" && e.id == 27)
        .max_by_key(|e| e.at)
        .and_then(|e| {
            let t = e.data.get("BootType")?;
            let t = t
                .strip_prefix("0x")
                .map_or_else(|| t.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
            Some(Start {
                at: e.at,
                how: Boot::from_type(t)?,
            })
        })
}

/// The files waiting for the restart: `PendingFileRenameOperations` holds
/// a pair of names for each (where from, where to; an empty one deletes).
pub fn pending_files(strings: usize) -> u32 {
    u32::try_from(strings.div_ceil(2)).unwrap_or(u32::MAX)
}

/// The XPath query of the drive and hardware errors and warnings of the
/// last 30 days in the System log.
pub fn errors_query() -> String {
    let providers: Vec<String> = DRIVE_PROVIDERS
        .iter()
        .chain([WHEA].iter())
        .map(|p| format!("@Name='{p}'"))
        .collect();
    format!(
        "*[System[Provider[{}] and (Level=1 or Level=2 or Level=3) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        providers.join(" or "),
        MONTH * 1000
    )
}

#[cfg(windows)]
pub use self::windows::{
    downloads_wait, read, read_build, read_devices, read_errors, read_restart, read_updates,
};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::*;

    use ::windows::core::{w, BSTR, HSTRING, PCWSTR};
    use ::windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_DevNode_Status, CM_Get_Device_ID_ListW,
        CM_Get_Device_ID_List_SizeW, CM_Locate_DevNodeW, CM_DEVNODE_STATUS_FLAGS,
        CM_GETIDLIST_FILTER_PRESENT, CM_LOCATE_DEVNODE_NORMAL, CM_PROB, CR_SUCCESS, DN_HAS_PROBLEM,
    };
    use ::windows::Win32::Devices::Properties::{DEVPKEY_NAME, DEVPROPTYPE};
    use ::windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, VARIANT_FALSE};
    use ::windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use ::windows::Win32::System::EventLog::{
        EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryForwardDirection,
        EvtQueryReverseDirection, EvtRender, EvtRenderEventXml, EVT_HANDLE,
    };
    use ::windows::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_LOCAL_MACHINE, REG_VALUE_TYPE, RRF_RT_REG_DWORD,
        RRF_RT_REG_MULTI_SZ, RRF_RT_REG_SZ,
    };
    use ::windows::Win32::System::SystemInformation::GetTickCount64;
    use ::windows::Win32::System::UpdateAgent::{
        utDriver, AutomaticUpdates, IAutomaticUpdates2, IUpdate3, IUpdateCollection,
        IUpdateSession, UpdateSession,
    };
    use ::windows::Win32::System::Variant::{VARIANT, VT_DATE};

    /// Everything, as of `now` (seconds since 1970).
    pub fn read(now: i64) -> Integrity {
        let errors = read_errors();
        let starts = query(
            "*[System[Provider[@Name='Microsoft-Windows-Kernel-Boot'] and EventID=27]]",
            true,
            1,
        )
        .unwrap_or_default();
        Integrity {
            build: read_build(),
            updates: read_updates(),
            restart: read_restart(),
            last_start: last_start(&starts),
            // SAFETY: no arguments. The count goes on through sleep and
            // fast startup, as Task Manager's up time does.
            up_since: Some(now - i64::try_from(unsafe { GetTickCount64() } / 1000).unwrap_or(0)),
            errors: errors.map(|(events, oldest)| Errors::of(&events, oldest, now)),
            devices: read_devices(),
        }
    }

    /// A value of `HKLM\key`, as text, a number or a list.
    fn reg(key: PCWSTR, name: PCWSTR, flags: u32) -> Option<Vec<u16>> {
        let mut size = 0u32;
        let mut kind = REG_VALUE_TYPE::default();
        // SAFETY: a size query, then a buffer of that size; both outlive
        // the calls.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                ::windows::Win32::System::Registry::REG_ROUTINE_FLAGS(flags),
                Some(&mut kind),
                None,
                Some(&mut size),
            )
            .ok()
            .ok()?;
            let mut buf = vec![0u16; (size as usize).div_ceil(2) + 1];
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                ::windows::Win32::System::Registry::REG_ROUTINE_FLAGS(flags),
                Some(&mut kind),
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
            .ok()
            .ok()?;
            buf.truncate((size as usize) / 2);
            Some(buf)
        }
    }

    fn text(v: &[u16]) -> String {
        let end = v.iter().position(|c| *c == 0).unwrap_or(v.len());
        String::from_utf16_lossy(&v[..end])
    }

    fn dword(v: &[u16]) -> Option<u32> {
        (v.len() >= 2).then(|| u32::from(v[0]) | (u32::from(v[1]) << 16))
    }

    const VERSION: PCWSTR = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");

    pub fn read_build() -> Option<Build> {
        let s = |name| reg(VERSION, name, RRF_RT_REG_SZ.0).map(|v| text(&v));
        Some(Build {
            version: s(w!("DisplayVersion")).unwrap_or_default(),
            build: s(w!("CurrentBuild"))?.trim().parse().ok()?,
            revision: reg(VERSION, w!("UBR"), RRF_RT_REG_DWORD.0)
                .and_then(|v| dword(&v))
                .unwrap_or(0),
            edition: s(w!("EditionID")).unwrap_or_default(),
        })
    }

    pub fn read_restart() -> Vec<Restart> {
        let mut why = Vec::new();
        let exists = |key: PCWSTR| {
            let mut k = HKEY::default();
            // SAFETY: the key is closed at once.
            unsafe {
                let open = ::windows::Win32::System::Registry::RegOpenKeyExW(
                    HKEY_LOCAL_MACHINE,
                    key,
                    None,
                    ::windows::Win32::System::Registry::KEY_READ,
                    &mut k,
                );
                if open.is_ok() {
                    let _ = ::windows::Win32::System::Registry::RegCloseKey(k);
                }
                open.is_ok()
            }
        };
        if exists(w!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired"
        )) {
            why.push(Restart::WindowsUpdate);
        }
        if exists(w!(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending"
        )) {
            why.push(Restart::Servicing);
        }
        let mut strings = 0;
        for name in [
            w!("PendingFileRenameOperations"),
            w!("PendingFileRenameOperations2"),
        ] {
            if let Some(v) = reg(
                w!("SYSTEM\\CurrentControlSet\\Control\\Session Manager"),
                name,
                RRF_RT_REG_MULTI_SZ.0,
            ) {
                // Strings one after another, each ended by a NUL, the
                // list by another; an empty string (a delete's target)
                // counts as one.
                let body = v.strip_suffix(&[0, 0]).unwrap_or(&v);
                if !body.is_empty() {
                    strings += body.split(|c| *c == 0).count();
                }
            }
        }
        if strings > 0 {
            why.push(Restart::Files(pending_files(strings)));
        }
        why
    }

    /// COM for this thread, while it lives.
    struct Com;
    impl Com {
        fn new() -> Option<Com> {
            // SAFETY: undone in Drop on the same thread.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok() }.map(|()| Com)
        }
    }
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: matches the call in `new`.
            unsafe { CoUninitialize() };
        }
    }

    /// The updates that are not installed, of Windows' last search: it keeps
    /// its result, so no network. On a thread with COM.
    fn offered() -> Option<IUpdateCollection> {
        // SAFETY: COM objects of Windows Update, used on this thread.
        unsafe {
            let session: IUpdateSession =
                CoCreateInstance(&UpdateSession, None, CLSCTX_INPROC_SERVER).ok()?;
            let searcher = session.CreateUpdateSearcher().ok()?;
            searcher.SetOnline(VARIANT_FALSE).ok()?;
            let found = searcher
                .Search(&BSTR::from("IsInstalled=0 and IsHidden=0"))
                .ok()?;
            found.Updates().ok()
        }
    }

    /// Whether what Windows downloaded is still to be installed: it would
    /// have to be downloaded again.
    pub fn downloads_wait() -> bool {
        if read_restart().contains(&Restart::WindowsUpdate) {
            return true;
        }
        let Some(_com) = Com::new() else {
            return false;
        };
        let Some(list) = offered() else {
            return false;
        };
        // SAFETY: as above.
        unsafe {
            (0..list.Count().unwrap_or(0)).any(|i| {
                list.get_Item(i)
                    .and_then(|u| u.IsDownloaded())
                    .is_ok_and(|b| b.as_bool())
            })
        }
    }

    pub fn read_updates() -> Option<Updates> {
        let _com = Com::new()?;
        // SAFETY: COM objects of Windows Update, used on this thread.
        unsafe {
            let list = offered()?;
            let mut u = Updates::default();
            for i in 0..list.Count().ok()? {
                let Ok(update) = list.get_Item(i) else {
                    continue;
                };
                let title = update.Title().map(|t| t.to_string()).unwrap_or_default();
                // Offered only to be browsed (a preview), or a driver
                // Windows does not choose itself: Settings' optional
                // updates.
                let browse = ::windows::core::Interface::cast::<IUpdate3>(&update)
                    .and_then(|u3| u3.BrowseOnly())
                    .is_ok_and(|b| b.as_bool());
                let chosen = update.AutoSelectOnWebSites().is_ok_and(|b| b.as_bool());
                if browse || (update.Type().ok() == Some(utDriver) && !chosen) {
                    u.optional.push(title);
                } else {
                    u.waiting.push(title);
                }
            }
            let auto: Option<IAutomaticUpdates2> =
                CoCreateInstance(&AutomaticUpdates, None, CLSCTX_INPROC_SERVER).ok();
            u.checked = auto
                .and_then(|a| a.Results().ok())
                .and_then(|r| r.LastSearchSuccessDate().ok())
                .and_then(|v: VARIANT| {
                    // A date (VT_DATE): its days, read as they are.
                    (v.vt() == VT_DATE).then(|| v.Anonymous.Anonymous.Anonymous.date)
                })
                .and_then(ole_date);
            Some(u)
        }
    }

    /// The longest Windows may take for the next events.
    const NEXT: u32 = 10_000;

    /// The System log's events matching `xpath`, newest first when
    /// `newest`, at most `most`; none when it cannot be read (its service is
    /// off, the log is damaged), which is not the same as nothing in it.
    fn query(xpath: &str, newest: bool, most: usize) -> Option<Vec<Event>> {
        let mut out = Vec::new();
        let q = HSTRING::from(xpath);
        let dir = if newest {
            EvtQueryReverseDirection
        } else {
            EvtQueryForwardDirection
        };
        // SAFETY: handles closed below; buffers outlive the calls.
        unsafe {
            let results = EvtQuery(None, w!("System"), &q, EvtQueryChannelPath.0 | dir.0).ok()?;
            let mut handles = [0isize; 32];
            let mut whole = true;
            'read: while out.len() < most {
                let mut got = 0u32;
                if let Err(e) = EvtNext(results, &mut handles, NEXT, 0, &mut got) {
                    whole = e.code() == ERROR_NO_MORE_ITEMS.to_hresult();
                    break;
                }
                for h in &handles[..got as usize] {
                    let event = EVT_HANDLE(*h);
                    if out.len() < most {
                        if let Some(e) = render(event).as_deref().and_then(parse_event) {
                            out.push(e);
                        }
                    }
                    let _ = EvtClose(event);
                }
                if got == 0 {
                    break 'read;
                }
            }
            let _ = EvtClose(results);
            whole.then_some(out)
        }
    }

    /// An event as XML.
    unsafe fn render(event: EVT_HANDLE) -> Option<String> {
        let (mut used, mut count) = (0u32, 0u32);
        // SAFETY: a size query, then a buffer of that size.
        unsafe {
            let _ = EvtRender(
                None,
                event,
                EvtRenderEventXml.0,
                0,
                None,
                &mut used,
                &mut count,
            );
            let mut buf = vec![0u16; (used as usize).div_ceil(2) + 1];
            let size = u32::try_from(buf.len() * 2).ok()?;
            EvtRender(
                None,
                event,
                EvtRenderEventXml.0,
                size,
                Some(buf.as_mut_ptr().cast()),
                &mut used,
                &mut count,
            )
            .ok()?;
            Some(text(&buf))
        }
    }

    /// The drive and hardware errors and warnings of the last 30 days, and
    /// when the System log begins; none when it cannot be read.
    pub fn read_errors() -> Option<(Vec<Event>, Option<i64>)> {
        let events = query(&errors_query(), true, 10_000)?;
        let first = query("*", false, 1)?;
        Some((events, first.first().map(|e| e.at)))
    }

    /// The present devices Device Manager marks with a problem; none when
    /// the list could not be read.
    pub fn read_devices() -> Option<Vec<Problem>> {
        let mut problems = Vec::new();
        // SAFETY: the list's size, then the list in a buffer of that size;
        // each node's status and name into buffers that outlive the calls.
        unsafe {
            let mut len = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR::null(), CM_GETIDLIST_FILTER_PRESENT)
                != CR_SUCCESS
            {
                return None;
            }
            let mut ids = vec![0u16; len as usize];
            if CM_Get_Device_ID_ListW(PCWSTR::null(), &mut ids, CM_GETIDLIST_FILTER_PRESENT)
                != CR_SUCCESS
            {
                return None;
            }
            for id in ids.split(|c| *c == 0).filter(|s| !s.is_empty()) {
                let mut z = id.to_vec();
                z.push(0);
                let mut node = 0u32;
                if CM_Locate_DevNodeW(&mut node, PCWSTR(z.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
                    != CR_SUCCESS
                {
                    continue;
                }
                let (mut status, mut problem) = (CM_DEVNODE_STATUS_FLAGS(0), CM_PROB(0));
                if CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) != CR_SUCCESS
                    || status.0 & DN_HAS_PROBLEM.0 == 0
                    || problem.0 == 0
                {
                    continue;
                }
                let mut kind = DEVPROPTYPE::default();
                let mut name = vec![0u16; 512];
                let mut size = u32::try_from(name.len() * 2).unwrap_or(0);
                let named = CM_Get_DevNode_PropertyW(
                    node,
                    &DEVPKEY_NAME,
                    &mut kind,
                    Some(name.as_mut_ptr().cast()),
                    &mut size,
                    0,
                ) == CR_SUCCESS;
                // No name: Device Manager says "Unknown device".
                problems.push(Problem {
                    name: if named { text(&name) } else { String::new() },
                    code: problem.0,
                });
            }
        }
        problems.sort_by(|a, b| a.name.cmp(&b.name));
        Some(problems)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOOT: &str = r#"<Event xmlns='http://schemas.microsoft.com/win/2004/08/events/event'><System><Provider Name='Microsoft-Windows-Kernel-Boot' Guid='{15ca44ff-4d7a-4baa-bba5-0998955e531e}'/><EventID>27</EventID><Version>1</Version><Level>4</Level><Task>33</Task><Opcode>0</Opcode><Keywords>0x8000000000000000</Keywords><TimeCreated SystemTime='2026-12-20T06:12:21.5000000Z'/><EventRecordID>4100</EventRecordID><Correlation/><Execution ProcessID='4' ThreadID='8'/><Channel>System</Channel><Computer>lab</Computer><Security/></System><EventData><Data Name='BootType'>0x1</Data><Data Name='LoadOptions'></Data></EventData></Event>"#;

    fn event(provider: &str, id: u32, level: u8, at: i64) -> Event {
        Event {
            provider: provider.into(),
            id,
            level,
            at,
            data: BTreeMap::new(),
        }
    }

    #[test]
    fn an_event_is_read_from_its_xml() {
        let e = parse_event(BOOT).unwrap();
        assert_eq!(e.provider, "Microsoft-Windows-Kernel-Boot");
        assert_eq!((e.id, e.level), (27, 4));
        assert_eq!(e.at, system_time("2026-12-20T06:12:21Z").unwrap());
        assert_eq!(e.data["BootType"], "0x1");
        assert_eq!(
            last_start(&[e]),
            Some(Start {
                at: 1_797_747_141,
                how: Boot::Fast
            })
        );
        assert_eq!(parse_event("<Event/>"), None);
    }

    #[test]
    fn times_and_dates() {
        assert_eq!(system_time("1970-01-01T00:00:00.0000000Z"), Some(0));
        assert_eq!(
            system_time("2026-12-20T06:12:21.5000000Z"),
            Some(1_797_747_141)
        );
        assert_eq!(system_time("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(system_time("2026-13-01T00:00:00Z"), None);
        // Windows Update's dates: days since 1899-12-30.
        assert_eq!(ole_date(25_569.0), Some(0));
        assert_eq!(ole_date(46_378.236_203_703_7), Some(1_797_918_008));
        assert_eq!(ole_date(0.0), None);
    }

    #[test]
    fn drive_errors_are_told_by_their_events() {
        assert_eq!(
            drive_error(&event("disk", 7, 2, 0)),
            Some(DriveError::BadBlock)
        );
        assert_eq!(
            drive_error(&event("disk", 153, 3, 0)),
            Some(DriveError::Retried)
        );
        assert_eq!(
            drive_error(&event("disk", 52, 2, 0)),
            Some(DriveError::Failing)
        );
        assert_eq!(
            drive_error(&event("Ntfs", 55, 2, 0)),
            Some(DriveError::FileSystem)
        );
        assert_eq!(
            drive_error(&event("Microsoft-Windows-Ntfs", 98, 3, 0)),
            Some(DriveError::FileSystem)
        );
        assert_eq!(
            drive_error(&event("stornvme", 129, 3, 0)),
            Some(DriveError::Reset)
        );
        assert_eq!(
            drive_error(&event("volmgr", 46, 2, 0)),
            Some(DriveError::Other)
        );
        // Information is not an error; nor is another provider's event.
        assert_eq!(drive_error(&event("disk", 7, 4, 0)), None);
        assert_eq!(drive_error(&event("Tcpip", 4199, 2, 0)), None);
    }

    #[test]
    fn the_last_30_days_are_counted() {
        let now = 100 * 86_400;
        let events = [
            event("disk", 153, 3, now - 3600),
            event("disk", 153, 3, now - 7200),
            event("disk", 7, 2, now - 86_400),
            // Older than 30 days: not counted.
            event("disk", 7, 2, now - 31 * 86_400),
            event(WHEA, 19, 3, now - 100),
            event(WHEA, 18, 2, now - 200),
            event(WHEA, 46, 4, now - 300),
        ];
        let e = Errors::of(&events, Some(now - 10 * 86_400), now);
        assert_eq!(e.drive_count(), 3);
        assert_eq!(e.drives[&DriveError::Retried], 2);
        assert_eq!(e.last_drive, Some(now - 3600));
        assert_eq!((e.corrected, e.uncorrected), (1, 1));
        assert_eq!(e.last_hardware, Some(now - 100));
        // The log began ten days ago: said, as it holds less than 30.
        assert_eq!(e.log_from, Some(now - 10 * 86_400));
        assert_eq!(Errors::of(&[], Some(now - 40 * 86_400), now).log_from, None);
    }

    #[test]
    fn restart_flags_and_the_query() {
        // Two names for each file; an odd list still counts the last one.
        assert_eq!(pending_files(22), 11);
        assert_eq!(pending_files(1), 1);
        let q = errors_query();
        assert!(q.contains("@Name='disk' or @Name='Ntfs'"));
        assert!(q.contains("@Name='Microsoft-Windows-WHEA-Logger'"));
        assert!(q.contains("timediff(@SystemTime) <= 2592000000"));
        assert!(Build {
            build: 26_300,
            ..Build::default()
        }
        .windows_11());
    }
}
