//! The drives (`07` P7 "Drives"): each drive's model, how it is attached,
//! its size and its volumes' free space, and what it says of its own
//! health: NVMe's SMART / Health Information log, an ATA drive's Device
//! Statistics log. Both are read without administrator rights, through
//! `IOCTL_STORAGE_QUERY_PROPERTY`'s protocol-specific query. From them
//! comes the verdict (Good, Watch, Replace soon) with its reasons, after
//! CrystalDiskInfo's: a drive that says it is failing, has used its rated
//! life or reports errors.

/// How a drive is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Nvme,
    Sata,
    Usb,
    Other,
}

impl Bus {
    /// From `STORAGE_BUS_TYPE`.
    pub fn from_windows(bus: i32) -> Bus {
        match bus {
            17 => Bus::Nvme,
            3 | 11 => Bus::Sata,
            7 => Bus::Usb,
            _ => Bus::Other,
        }
    }
}

/// What VANTA makes of a drive's health, the worst last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    Good,
    Watch,
    ReplaceSoon,
}

/// Why a verdict is not Good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The drive reports a critical warning of its own (NVMe: its spare
    /// under its threshold, its reliability degraded, or read only).
    DriveWarns,
    /// Its spare area is under the threshold it gives.
    SpareLow,
    /// It has used its rated endurance.
    WornOut,
    /// 10 % or less of its rated endurance is left.
    NearlyWorn,
    /// Errors it could not correct when reading (NVMe: media and data
    /// integrity errors; ATA: reported uncorrectable errors).
    MediaErrors(u64),
    /// Sectors moved away from damaged places.
    Reallocated(u64),
    /// Sectors waiting to be moved.
    Pending(u64),
    /// It has been over its warning temperature.
    TooHot,
}

/// What a drive says of its own health, as far as it says it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Health {
    /// Its rated life left, percent (an SSD's endurance).
    pub life: Option<u8>,
    pub celsius: Option<i32>,
    pub hours: Option<u64>,
    /// Bytes written over its life.
    pub written: Option<u64>,
    pub unsafe_shutdowns: Option<u64>,
    pub media_errors: Option<u64>,
    pub reallocated: Option<u64>,
    pub pending: Option<u64>,
    pub verdict: Option<Verdict>,
    /// Why its verdict is not Good, the worst first.
    pub reasons: Vec<Reason>,
}

impl Health {
    /// The hours of work its rated life still has at the pace of its hours
    /// so far, at least: drives count whole percents, so the one it is in
    /// counts as used. None when it does not say, or has used too little
    /// to tell.
    pub fn hours_left(&self) -> Option<u64> {
        let (life, hours) = (u64::from(self.life?), self.hours?);
        let used = 100u64.checked_sub(life)?;
        (used >= 1 && hours >= 100)
            .then(|| hours.saturating_mul(life.saturating_sub(1)) / (used + 1))
    }
}

/// A volume on a drive: its letter and space.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volume {
    pub letter: char,
    pub total: u64,
    pub free: u64,
    /// NTFS: Windows can look it over and mend it while it is in use.
    pub ntfs: bool,
}

/// A drive as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// Windows' number (`\\.\PhysicalDrive<n>`).
    pub number: u32,
    pub model: String,
    pub bus: Bus,
    /// Whether it is solid state (it pays no seek penalty), when known.
    pub solid: Option<bool>,
    /// Bytes.
    pub size: u64,
    pub volumes: Vec<Volume>,
    /// None when it says nothing Windows lets VANTA read.
    pub health: Option<Health>,
    /// Whether it accepts TRIM, when known.
    pub trim: Option<bool>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    let mut v = [0u8; 8];
    v.copy_from_slice(&b[at..at + 8]);
    u64::from_le_bytes(v)
}

/// The log page of 512 bytes in a `STORAGE_PROTOCOL_DATA_DESCRIPTOR`:
/// version, size, then the protocol data, whose offset counts from its own
/// start. None in an answer that is too short for it: a drive in a case of
/// its own may say anything.
fn page_in(answer: &[u8]) -> Option<Vec<u8>> {
    const START: usize = 8;
    if answer.len() < START + 24 {
        return None;
    }
    let offset = START.checked_add(u32_at(answer, START + 16) as usize)?;
    let length = u32_at(answer, START + 20) as usize;
    let page = answer.get(offset..offset.checked_add(512)?)?;
    (length >= 512).then(|| page.to_vec())
}

/// A 128-bit counter of NVMe's log, held as far as a `u64` goes.
fn counter(b: &[u8], at: usize) -> u64 {
    let mut v = [0u8; 16];
    v.copy_from_slice(&b[at..at + 16]);
    u64::try_from(u128::from_le_bytes(v)).unwrap_or(u64::MAX)
}

/// NVMe's SMART / Health Information log (log page 2), as read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NvmeLog {
    pub critical_warning: u8,
    /// Kelvin; 0 when it gives none.
    pub kelvin: u16,
    pub available_spare: u8,
    pub spare_threshold: u8,
    /// Its rated endurance used, percent (past 100 when it is past it).
    pub percentage_used: u8,
    /// Units of 512 000 bytes.
    pub units_written: u64,
    pub power_on_hours: u64,
    pub unsafe_shutdowns: u64,
    pub media_errors: u64,
}

impl NvmeLog {
    /// Reads the 512-byte log (NVMe base specification, "SMART / Health
    /// Information"); none when it is shorter, or when it says what no
    /// drive can.
    pub fn parse(log: &[u8]) -> Option<NvmeLog> {
        if log.len() < 512 {
            return None;
        }
        Some(NvmeLog {
            critical_warning: log[0],
            kelvin: u16_at(log, 1),
            available_spare: log[3],
            spare_threshold: log[4],
            percentage_used: log[5],
            units_written: counter(log, 48),
            power_on_hours: counter(log, 128),
            unsafe_shutdowns: counter(log, 144),
            media_errors: counter(log, 160),
        })
        .filter(NvmeLog::possible)
    }

    /// Whether a drive can say this: its spare space in percent, its
    /// temperature under 500 K (227 °C), its hours under a million (114
    /// years). A virtual machine's drive can answer with what was in the
    /// memory (VMware's: 12 032 K, 2^64 hours, spare space used up), and
    /// one impossible figure leaves the others unknown.
    fn possible(&self) -> bool {
        self.available_spare <= 100
            && self.spare_threshold <= 100
            && self.kelvin < 500
            && self.power_on_hours < 1_000_000
    }

    /// What it says, judged.
    pub fn health(&self) -> Health {
        let mut found = Vec::new();
        // Bits 0, 2, 3: spare, reliability, read only.
        if self.critical_warning & 0b1101 != 0 {
            found.push((Verdict::ReplaceSoon, Reason::DriveWarns));
        }
        if self.spare_threshold > 0 && self.available_spare < self.spare_threshold {
            found.push((Verdict::ReplaceSoon, Reason::SpareLow));
        }
        worn(&mut found, Some(self.percentage_used));
        if self.media_errors > 0 {
            found.push((Verdict::Watch, Reason::MediaErrors(self.media_errors)));
        }
        // Bit 1: temperature.
        if self.critical_warning & 0b10 != 0 {
            found.push((Verdict::Watch, Reason::TooHot));
        }
        let (verdict, reasons) = settle(found);
        Health {
            life: Some(100u8.saturating_sub(self.percentage_used)),
            celsius: (self.kelvin > 0).then(|| i32::from(self.kelvin) - 273),
            hours: Some(self.power_on_hours),
            written: Some(self.units_written.saturating_mul(512_000)),
            unsafe_shutdowns: Some(self.unsafe_shutdowns),
            media_errors: Some(self.media_errors),
            reallocated: None,
            pending: None,
            verdict: Some(verdict),
            reasons,
        }
    }
}

/// The pages of ATA's Device Statistics log (log 04h) VANTA reads.
pub const ATA_PAGES: [u8; 5] = [1, 3, 4, 5, 7];

/// ATA's Device Statistics (ACS-4, log 04h), from the pages read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AtaStats {
    pub power_on_hours: Option<u64>,
    /// Logical sectors written.
    pub sectors_written: Option<u64>,
    pub reallocated: Option<u64>,
    pub candidates: Option<u64>,
    pub uncorrectable: Option<u64>,
    pub celsius: Option<i32>,
    pub percentage_used: Option<u8>,
}

/// A statistic: its value when the drive marks it supported and valid
/// (bits 63 and 62), its 48 low bits.
fn statistic(page: &[u8], at: usize) -> Option<u64> {
    let q = u64_at(page, at);
    (q >> 62 == 0b11).then_some(q & 0xFFFF_FFFF_FFFF)
}

impl AtaStats {
    /// Reads `pages`, each `(its number, its 512 bytes)`; a page whose
    /// header names another page, or that is short, is left out.
    pub fn parse(pages: &[(u8, Vec<u8>)]) -> AtaStats {
        let mut s = AtaStats::default();
        for (number, page) in pages {
            // Its header: revision (2 bytes), then its number.
            if page.len() < 512 || page[2] != *number {
                continue;
            }
            match number {
                1 => {
                    s.power_on_hours = statistic(page, 16);
                    s.sectors_written = statistic(page, 24);
                }
                3 => {
                    s.reallocated = statistic(page, 32);
                    s.candidates = statistic(page, 56);
                }
                4 => s.uncorrectable = statistic(page, 8),
                5 => s.celsius = statistic(page, 8).map(|v| i32::from(v as u8 as i8)),
                7 => s.percentage_used = statistic(page, 8).map(|v| v as u8),
                _ => {}
            }
        }
        s
    }

    /// Whether it said anything.
    pub fn any(&self) -> bool {
        *self != AtaStats::default()
    }

    /// What it says, judged.
    pub fn health(&self) -> Health {
        let mut found = Vec::new();
        worn(&mut found, self.percentage_used);
        if let Some(n) = self.uncorrectable.filter(|n| *n > 0) {
            found.push((Verdict::Watch, Reason::MediaErrors(n)));
        }
        if let Some(n) = self.reallocated.filter(|n| *n > 0) {
            found.push((Verdict::Watch, Reason::Reallocated(n)));
        }
        if let Some(n) = self.candidates.filter(|n| *n > 0) {
            found.push((Verdict::Watch, Reason::Pending(n)));
        }
        let (verdict, reasons) = settle(found);
        Health {
            life: self.percentage_used.map(|u| 100u8.saturating_sub(u)),
            celsius: self.celsius,
            hours: self.power_on_hours,
            written: self.sectors_written.map(|n| n.saturating_mul(512)),
            unsafe_shutdowns: None,
            media_errors: self.uncorrectable,
            reallocated: self.reallocated,
            pending: self.candidates,
            verdict: Some(verdict),
            reasons,
        }
    }
}

fn worn(found: &mut Vec<(Verdict, Reason)>, used: Option<u8>) {
    match used {
        Some(u) if u >= 100 => found.push((Verdict::ReplaceSoon, Reason::WornOut)),
        Some(u) if u >= 90 => found.push((Verdict::Watch, Reason::NearlyWorn)),
        _ => {}
    }
}

fn settle(mut found: Vec<(Verdict, Reason)>) -> (Verdict, Vec<Reason>) {
    // Stable: the same verdict keeps the order found.
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let verdict = found.first().map_or(Verdict::Good, |f| f.0);
    (verdict, found.into_iter().map(|f| f.1).collect())
}

/// What `STORAGE_DEVICE_DESCRIPTOR` says: the model (its vendor before it
/// when it gives one that the model does not start with), how it is
/// attached, and whether its media can be taken out.
pub fn describe(d: &[u8]) -> Option<(String, Bus, bool)> {
    if d.len() < 32 {
        return None;
    }
    let text = |at: usize| -> String {
        let start = u32_at(d, at) as usize;
        if start == 0 || start >= d.len() {
            return String::new();
        }
        let end = d[start..]
            .iter()
            .position(|b| *b == 0)
            .map_or(d.len(), |n| start + n);
        String::from_utf8_lossy(&d[start..end]).trim().to_owned()
    };
    let (vendor, product) = (text(12), text(16));
    let model = if vendor.is_empty() || product.starts_with(&vendor) {
        product
    } else {
        format!("{vendor} {product}")
    };
    Some((model, Bus::from_windows(u32_at(d, 28) as i32), d[10] != 0))
}

/// Windows' TRIM: on unless `DisableDeleteNotification` (NTFS's) says
/// otherwise; none when it cannot be read.
pub fn trim_on(value: Option<u32>) -> bool {
    value.unwrap_or(0) == 0
}

#[cfg(windows)]
pub use self::windows::{
    fixed_letters, is_ntfs, is_windows_own, optimise_command, read, scan_command,
    whole_check_command, windows_trim,
};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{describe, AtaStats, Drive, NvmeLog, Volume, ATA_PAGES};
    use std::mem::size_of;
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
        FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, OPEN_EXISTING,
    };
    use windows::Win32::System::Ioctl::{
        IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_STORAGE_QUERY_PROPERTY,
    };
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD};
    use windows::Win32::System::IO::DeviceIoControl;

    /// The drive numbers tried.
    const NUMBERS: u32 = 32;
    const DRIVE_FIXED: u32 = 3;
    /// `STORAGE_PROPERTY_ID`s and the protocol query's values.
    const DEVICE_PROPERTY: u32 = 0;
    const SEEK_PENALTY: u32 = 7;
    const TRIM: u32 = 8;
    const PROTOCOL_SPECIFIC: u32 = 50;
    const PROTOCOL_ATA: u32 = 2;
    const PROTOCOL_NVME: u32 = 3;
    /// `NVMeDataTypeLogPage` and `AtaDataTypeLogPage`.
    const LOG_PAGE: u32 = 2;
    const NVME_HEALTH: u32 = 2;
    const ATA_STATISTICS: u32 = 4;
    /// `STORAGE_PROPERTY_QUERY`'s fixed part, and the protocol data's.
    const QUERY: usize = 8;
    const PROTOCOL_DATA: usize = 40;

    /// A handle that closes itself.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle this owns, closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// `path` opened to be asked, not read: no rights are needed.
    fn open(path: &str) -> Option<Handle> {
        let name = HSTRING::from(path);
        // SAFETY: a name that outlives the call.
        let h = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        h.ok().map(Handle)
    }

    /// `code` asked of `h` with `input`; the bytes it gave back.
    fn ask(h: &Handle, code: u32, input: &[u8], room: usize) -> Option<Vec<u8>> {
        let mut out = vec![0u8; room];
        let mut got = 0u32;
        // SAFETY: both buffers live through the call, their lengths given.
        let asked = unsafe {
            DeviceIoControl(
                h.0,
                code,
                (!input.is_empty()).then_some(input.as_ptr().cast()),
                input.len() as u32,
                Some(out.as_mut_ptr().cast()),
                room as u32,
                Some(&mut got),
                None,
            )
        };
        asked.ok()?;
        out.truncate(got as usize);
        Some(out)
    }

    /// A standard query of `property`.
    fn property(h: &Handle, property: u32, room: usize) -> Option<Vec<u8>> {
        let mut q = [0u8; 12];
        q[..4].copy_from_slice(&property.to_le_bytes());
        ask(h, IOCTL_STORAGE_QUERY_PROPERTY, &q, room)
    }

    /// A descriptor's flag at byte 8 (`DEVICE_SEEK_PENALTY_DESCRIPTOR`,
    /// `DEVICE_TRIM_DESCRIPTOR`).
    fn flag(h: &Handle, which: u32) -> Option<bool> {
        let d = property(h, which, 12)?;
        (d.len() >= 9).then(|| d[8] != 0)
    }

    /// A protocol's log page of 512 bytes (`value`, `sub`).
    fn log_page(h: &Handle, protocol: u32, value: u32, sub: u32) -> Option<Vec<u8>> {
        let mut q = vec![0u8; QUERY + PROTOCOL_DATA + 512];
        q[0..4].copy_from_slice(&PROTOCOL_SPECIFIC.to_le_bytes());
        let p = QUERY;
        q[p..p + 4].copy_from_slice(&protocol.to_le_bytes());
        q[p + 4..p + 8].copy_from_slice(&LOG_PAGE.to_le_bytes());
        q[p + 8..p + 12].copy_from_slice(&value.to_le_bytes());
        q[p + 12..p + 16].copy_from_slice(&sub.to_le_bytes());
        q[p + 16..p + 20].copy_from_slice(&(PROTOCOL_DATA as u32).to_le_bytes());
        q[p + 20..p + 24].copy_from_slice(&512u32.to_le_bytes());
        let room = q.len();
        super::page_in(&ask(h, IOCTL_STORAGE_QUERY_PROPERTY, &q, room)?)
    }

    /// Every drive Windows has, but those whose media can be taken out.
    pub fn read() -> Vec<Drive> {
        let volumes = volumes();
        (0..NUMBERS)
            .filter_map(|n| {
                let h = open(&format!(r"\\.\PhysicalDrive{n}"))?;
                let (model, bus, removable) = describe(&property(&h, DEVICE_PROPERTY, 1024)?)?;
                if removable {
                    return None;
                }
                let size = ask(&h, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[], 256)
                    .filter(|g| g.len() >= 32)
                    .map_or(0, |g| super::u64_at(&g, 24));
                let health = match bus {
                    super::Bus::Nvme => log_page(&h, PROTOCOL_NVME, NVME_HEALTH, 0)
                        .and_then(|l| NvmeLog::parse(&l))
                        .map(|l| l.health()),
                    _ => {
                        let pages: Vec<(u8, Vec<u8>)> = ATA_PAGES
                            .into_iter()
                            .filter_map(|p| {
                                Some((p, log_page(&h, PROTOCOL_ATA, ATA_STATISTICS, u32::from(p))?))
                            })
                            .collect();
                        let stats = AtaStats::parse(&pages);
                        stats.any().then(|| stats.health())
                    }
                };
                Some(Drive {
                    number: n,
                    model,
                    bus,
                    solid: flag(&h, SEEK_PENALTY).map(|seeks| !seeks),
                    size,
                    volumes: volumes
                        .iter()
                        .filter(|(on, _)| *on == n)
                        .map(|(_, v)| v.clone())
                        .collect(),
                    health,
                    trim: flag(&h, TRIM),
                })
            })
            .collect()
    }

    /// The letters of the fixed volumes.
    pub fn fixed_letters() -> Vec<char> {
        // SAFETY: a plain query.
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| char::from(b'A' + i))
            .filter(|letter| {
                let root = HSTRING::from(format!("{letter}:\\"));
                // SAFETY: a name that outlives the call.
                unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED }
            })
            .collect()
    }

    /// The fixed volumes, each with the drive it starts on.
    fn volumes() -> Vec<(u32, Volume)> {
        fixed_letters()
            .into_iter()
            .filter_map(|letter| {
                let root = HSTRING::from(format!("{letter}:\\"));
                let h = open(&format!(r"\\.\{letter}:"))?;
                let extents = ask(&h, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[], 8 + 24 * 8)?;
                // VOLUME_DISK_EXTENTS: a count, then DISK_EXTENTs from 8.
                if extents.len() < 12 || super::u32_at(&extents, 0) == 0 {
                    return None;
                }
                let drive = super::u32_at(&extents, 8);
                let (mut free, mut total) = (0u64, 0u64);
                // SAFETY: a name that outlives the call, two out values.
                unsafe {
                    GetDiskFreeSpaceExW(
                        PCWSTR(root.as_ptr()),
                        None,
                        Some(&mut total),
                        Some(&mut free),
                    )
                }
                .ok()?;
                Some((
                    drive,
                    Volume {
                        letter,
                        total,
                        free,
                        ntfs: is_ntfs(letter),
                    },
                ))
            })
            .collect()
    }

    /// Whether the volume `letter` is NTFS.
    pub fn is_ntfs(letter: char) -> bool {
        let root = HSTRING::from(format!("{letter}:\\"));
        let mut name = [0u16; 32];
        // SAFETY: a name that outlives the call; `name` with its length.
        let read = unsafe {
            GetVolumeInformationW(
                PCWSTR(root.as_ptr()),
                None,
                None,
                None,
                None,
                Some(&mut name),
            )
        };
        let end = name.iter().position(|c| *c == 0).unwrap_or(name.len());
        read.is_ok() && String::from_utf16_lossy(&name[..end]) == "NTFS"
    }

    /// Windows' TRIM, from NTFS's `DisableDeleteNotification`.
    pub fn windows_trim() -> bool {
        let key = HSTRING::from(r"SYSTEM\CurrentControlSet\Control\FileSystem");
        let name = HSTRING::from("DisableDeleteNotification");
        let mut value = 0u32;
        let mut size = size_of::<u32>() as u32;
        // SAFETY: the names outlive the call; `value` holds a DWORD.
        let read = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                PCWSTR(key.as_ptr()),
                PCWSTR(name.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
        };
        super::trim_on(read.is_ok().then_some(value))
    }

    /// What optimises the volume `letter` as Windows' Optimize Drives
    /// does (TRIM on a solid-state drive, defragmenting on another): the
    /// program and its arguments.
    pub fn optimise_command(letter: char) -> Option<(std::path::PathBuf, Vec<String>)> {
        tool("defrag.exe", letter, "/O")
    }

    /// What looks the volume `letter`'s file system over and mends it
    /// while Windows runs (what it cannot mend then, Windows mends at its
    /// next start): the program and its arguments.
    pub fn scan_command(letter: char) -> Option<(std::path::PathBuf, Vec<String>)> {
        tool("chkdsk.exe", letter, "/scan")
    }

    /// What checks the volume `letter` whole and mends it at once, for
    /// which it takes the volume to itself; it leaves one in use alone.
    /// It finds what the look above does not: a wrong map of the free
    /// places.
    pub fn whole_check_command(letter: char) -> Option<(std::path::PathBuf, Vec<String>)> {
        tool("chkdsk.exe", letter, "/f")
    }

    /// Whether Windows runs from the volume `letter`, or does not say:
    /// such a volume is never free for the whole check.
    pub fn is_windows_own(letter: char) -> bool {
        std::env::var("SystemRoot").map_or(true, |root| {
            root.chars()
                .next()
                .is_none_or(|c| c.eq_ignore_ascii_case(&letter))
        })
    }

    /// Windows' own `program` on the volume `letter`.
    fn tool(program: &str, letter: char, how: &str) -> Option<(std::path::PathBuf, Vec<String>)> {
        if !letter.is_ascii_uppercase() {
            return None;
        }
        let system = std::env::var_os("SystemRoot")?;
        let exe = std::path::Path::new(&system).join("System32").join(program);
        Some((exe, vec![format!("{letter}:"), how.to_owned()]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nvme(f: impl FnOnce(&mut [u8; 512])) -> Health {
        let mut b = [0u8; 512];
        b[1..3].copy_from_slice(&326u16.to_le_bytes());
        b[3] = 100;
        b[4] = 10;
        b[5] = 3;
        b[48..64].copy_from_slice(&20_000u128.to_le_bytes());
        b[128..144].copy_from_slice(&565u128.to_le_bytes());
        b[144..160].copy_from_slice(&120u128.to_le_bytes());
        f(&mut b);
        NvmeLog::parse(&b).unwrap().health()
    }

    /// A drive in a case of its own that answers with a few bytes ended
    /// VANTA, from the weekly check too.
    #[test]
    fn an_answer_too_short_for_a_page_is_none() {
        let mut whole = vec![0u8; 8 + 40 + 512];
        whole[24..28].copy_from_slice(&40u32.to_le_bytes());
        whole[28..32].copy_from_slice(&512u32.to_le_bytes());
        whole[48] = 7;
        assert_eq!(page_in(&whole).map(|p| (p.len(), p[0])), Some((512, 7)));
        for len in [0, 8, 24, 31, 32, whole.len() - 1] {
            assert_eq!(page_in(&whole[..len]), None, "{len}");
        }
        whole[24..28].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(page_in(&whole), None);
    }

    #[test]
    fn an_nvme_log_reads_as_the_specification_lays_it_out() {
        let h = nvme(|_| {});
        assert_eq!(h.celsius, Some(53));
        assert_eq!(h.life, Some(97));
        assert_eq!(h.hours, Some(565));
        assert_eq!(h.unsafe_shutdowns, Some(120));
        assert_eq!(h.written, Some(10_240_000_000));
        assert_eq!((h.verdict, h.reasons), (Some(Verdict::Good), vec![]));
        assert_eq!(NvmeLog::parse(&[0; 100]), None);
    }

    #[test]
    fn the_life_left_is_told_in_hours_at_the_pace_so_far() {
        let worn = |used: u8, hours: u64| {
            nvme(|b| {
                b[5] = used;
                b[128..144].copy_from_slice(&u128::from(hours).to_le_bytes());
            })
            .hours_left()
        };
        // 3 % in 565 hours: 96 more, each of at most a fourth of them.
        assert_eq!(worn(3, 565), Some(13_560));
        assert_eq!(worn(50, 20_000), Some(19_215));
        // Too little used, or too few hours, to tell.
        assert_eq!(worn(0, 5_000), None);
        assert_eq!(worn(1, 40), None);
        // Nothing left, and past it.
        assert_eq!(worn(100, 30_000), Some(0));
        assert_eq!(worn(140, 30_000), Some(0));
        assert_eq!(Health::default().hours_left(), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_own_tools_are_asked_for_one_volume_each() {
        let (exe, args) = scan_command('C').unwrap();
        assert!(exe.ends_with("System32/chkdsk.exe"));
        assert_eq!(args, ["C:", "/scan"]);
        let (exe, args) = whole_check_command('D').unwrap();
        assert!(exe.ends_with("System32/chkdsk.exe"));
        // Never `/x`, which takes the volume from programs that use it.
        assert_eq!(args, ["D:", "/f"]);
        assert!(whole_check_command('?').is_none());
        let own = std::env::var("SystemRoot").unwrap().chars().next().unwrap();
        assert!(is_windows_own(own) && !is_windows_own('?'));
        let (exe, args) = optimise_command('D').unwrap();
        assert!(exe.ends_with("System32/defrag.exe"));
        assert_eq!(args, ["D:", "/O"]);
        assert!(scan_command('c').is_none() && scan_command('/').is_none());
    }

    #[test]
    fn a_log_no_drive_can_give_is_none() {
        // As VMware's virtual NVMe drive answers: judged, it was "Replace
        // soon" at 11 759 °C.
        let mut b = [0u8; 512];
        b[1..3].copy_from_slice(&12_032u16.to_le_bytes());
        b[4] = 10;
        b[128..144].copy_from_slice(&[0xFF; 16]);
        assert_eq!(NvmeLog::parse(&b), None);
        // Each impossible figure alone is enough; the most a drive can
        // say is taken.
        let one = |f: &dyn Fn(&mut [u8; 512])| {
            let mut b = [0u8; 512];
            b[1..3].copy_from_slice(&313u16.to_le_bytes());
            b[3] = 100;
            b[4] = 10;
            f(&mut b);
            NvmeLog::parse(&b).is_some()
        };
        assert!(one(&|_| {}));
        assert!(one(&|b| b[5] = 255));
        assert!(one(&|b| b[1..3].fill(0)), "no temperature given");
        assert!(!one(&|b| b[1..3].copy_from_slice(&500u16.to_le_bytes())));
        assert!(!one(&|b| b[3] = 101));
        assert!(!one(&|b| b[4] = 255));
        assert!(!one(
            &|b| b[128..132].copy_from_slice(&1_000_000u32.to_le_bytes())
        ));
    }

    #[test]
    fn an_nvme_drive_that_warns_wears_out_or_errs_is_judged() {
        let h = nvme(|b| b[0] = 0b100);
        assert_eq!(
            (h.verdict, h.reasons),
            (Some(Verdict::ReplaceSoon), vec![Reason::DriveWarns])
        );
        assert_eq!(nvme(|b| b[3] = 5).verdict, Some(Verdict::ReplaceSoon));
        let h = nvme(|b| b[5] = 92);
        assert_eq!(
            (h.verdict, h.reasons),
            (Some(Verdict::Watch), vec![Reason::NearlyWorn])
        );
        assert_eq!(h.life, Some(8));
        let h = nvme(|b| {
            b[5] = 120;
            b[160] = 3;
        });
        assert_eq!(h.life, Some(0));
        assert_eq!(h.reasons, vec![Reason::WornOut, Reason::MediaErrors(3)]);
        let h = nvme(|b| b[0] = 0b10);
        assert_eq!(
            (h.verdict, h.reasons),
            (Some(Verdict::Watch), vec![Reason::TooHot])
        );
    }

    /// A Device Statistics page: its header and `(offset, value)`s, each
    /// marked supported and valid.
    fn page(number: u8, values: &[(usize, u64)]) -> (u8, Vec<u8>) {
        let mut p = vec![0u8; 512];
        p[0] = 1;
        p[2] = number;
        for (at, v) in values {
            let q = (0b11u64 << 62) | v;
            p[*at..*at + 8].copy_from_slice(&q.to_le_bytes());
        }
        (number, p)
    }

    #[test]
    fn ata_statistics_read_as_acs_lays_them_out() {
        let s = AtaStats::parse(&[
            page(1, &[(16, 1234), (24, 2_000_000)]),
            page(5, &[(8, 41)]),
            page(7, &[(8, 4)]),
        ]);
        let h = s.health();
        assert_eq!(h.hours, Some(1234));
        assert_eq!(h.written, Some(1_024_000_000));
        assert_eq!(h.celsius, Some(41));
        assert_eq!(h.life, Some(96));
        assert_eq!(h.verdict, Some(Verdict::Good));
        // A value not marked valid, and a page that is another, say nothing.
        let mut unmarked = page(5, &[]);
        unmarked.1[8] = 40;
        let mut other = page(1, &[(16, 9)]);
        other.0 = 3;
        assert!(!AtaStats::parse(&[unmarked, other]).any());
        // Below zero.
        assert_eq!(AtaStats::parse(&[page(5, &[(8, 0xFB)])]).celsius, Some(-5));
    }

    #[test]
    fn an_ata_drive_with_moved_or_unreadable_sectors_is_watched() {
        let s = AtaStats::parse(&[page(3, &[(32, 8), (56, 2)]), page(4, &[(8, 1)])]);
        let h = s.health();
        assert_eq!(h.verdict, Some(Verdict::Watch));
        assert_eq!(
            h.reasons,
            vec![
                Reason::MediaErrors(1),
                Reason::Reallocated(8),
                Reason::Pending(2)
            ]
        );
        let worn = AtaStats::parse(&[page(7, &[(8, 100)])]).health();
        assert_eq!(
            (worn.verdict, worn.life),
            (Some(Verdict::ReplaceSoon), Some(0))
        );
    }

    #[test]
    fn a_device_descriptor_names_the_drive() {
        let mut d = vec![0u8; 128];
        d[12..16].copy_from_slice(&64u32.to_le_bytes());
        d[16..20].copy_from_slice(&80u32.to_le_bytes());
        d[28..32].copy_from_slice(&17u32.to_le_bytes());
        d[64..68].copy_from_slice(b"ACME");
        d[80..96].copy_from_slice(b"Fast SSD 512GB  ");
        assert_eq!(
            describe(&d),
            Some(("ACME Fast SSD 512GB".to_owned(), Bus::Nvme, false))
        );
        // No vendor, or a model that starts with it.
        d[12..16].copy_from_slice(&0u32.to_le_bytes());
        d[10] = 1;
        d[28..32].copy_from_slice(&7u32.to_le_bytes());
        assert_eq!(
            describe(&d),
            Some(("Fast SSD 512GB".to_owned(), Bus::Usb, true))
        );
        assert_eq!(describe(&[0; 8]), None);
    }

    /// This PC's drives, read as the page reads them (to set beside
    /// CrystalDiskInfo): `cargo test -p vanta-health the_drives_here --
    /// --ignored --nocapture`.
    #[cfg(windows)]
    #[test]
    #[ignore = "reads this PC's drives; run by hand"]
    fn the_drives_here() {
        let drives = read();
        for d in &drives {
            println!("{d:#?}");
        }
        println!("Windows' TRIM on: {}", windows_trim());
        assert!(!drives.is_empty());
    }

    #[test]
    fn trim_is_on_unless_windows_turned_it_off() {
        assert!(trim_on(None));
        assert!(trim_on(Some(0)));
        assert!(!trim_on(Some(1)));
    }
}
