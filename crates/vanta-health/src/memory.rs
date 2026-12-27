//! Memory (`07` P7): how much is in use and what holds it, the standby
//! list, the page file, and asking programs to give back what they hold
//! but are not using.
//!
//! All of it is read without rights: the totals from
//! `GlobalMemoryStatusEx` and `GetPerformanceInfo`, the rest from Windows'
//! performance counters (`\Memory\Standby Cache …`, `\Paging File(*)\…`,
//! `\Process(*)\Working Set - Private`, the figure Task Manager's Memory
//! column shows). Freeing memory empties the working sets of the processes
//! that run as this account, with Windows' documented `EmptyWorkingSet`:
//! the person's own programs; Windows' own and other accounts' keep
//! theirs, even when VANTA runs with rights. Nothing purges the
//! standby list (only an undocumented call does).

use std::collections::BTreeMap;
use std::path::PathBuf;

/// The memory as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Usage {
    /// The memory Windows can use.
    pub total: u64,
    /// What programs can have now: free, and the standby list.
    pub available: u64,
    /// What programs have asked for, in memory and the page files.
    pub committed: u64,
    /// The most that can be asked for: memory and the page files.
    pub commit_limit: u64,
    /// Files Windows keeps in memory to open them faster, counted as
    /// available (`None` when the counters cannot be read).
    pub standby: Option<u64>,
}

impl Usage {
    /// What is in use.
    pub fn in_use(&self) -> u64 {
        self.total.saturating_sub(self.available)
    }

    /// What is in use, in whole percent of the total.
    pub fn load(&self) -> u8 {
        if self.total == 0 {
            return 0;
        }
        let p = (self.in_use() as f64 * 100.0 / self.total as f64).round();
        p.clamp(0.0, 100.0) as u8
    }

    /// The page files' room together: what can be committed beyond memory.
    pub fn page_files(&self) -> u64 {
        self.commit_limit.saturating_sub(self.total)
    }
}

/// One page file.
#[derive(Debug, Clone, PartialEq)]
pub struct PageFile {
    /// Where it is, as Windows names it (`C:\pagefile.sys`).
    pub path: String,
    /// How much of it is in use now, in percent.
    pub usage: f64,
    /// The most of it in use since Windows started, in percent.
    pub peak: f64,
}

impl PageFile {
    /// The drive it is on, when its path names one.
    pub fn drive(&self) -> Option<char> {
        let mut chars = self.path.chars();
        let letter = chars.next()?;
        (letter.is_ascii_alphabetic() && chars.next() == Some(':'))
            .then(|| letter.to_ascii_uppercase())
    }
}

/// Who sets the page files' size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Managed {
    /// Windows sizes them (`?:\pagefile.sys`, or a file without sizes or
    /// with `0 0`).
    Windows,
    /// A size set by hand.
    Set,
    /// No page file.
    None,
}

/// Who sets the page files' size, from the `PagingFiles` value of
/// `HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Memory
/// Management`: one line per file, its path then its first and largest
/// size in megabytes.
pub fn managed(lines: &[String]) -> Managed {
    let files: Vec<Vec<&str>> = lines
        .iter()
        .map(|l| l.split_whitespace().collect::<Vec<_>>())
        .filter(|parts| !parts.is_empty())
        .collect();
    if files.is_empty() {
        return Managed::None;
    }
    let by_windows = |parts: &Vec<&str>| {
        parts[0].starts_with("?:")
            || parts.len() == 1
            || parts[1..].iter().all(|s| s.parse::<u64>() == Ok(0))
    };
    if files.iter().all(by_windows) {
        Managed::Windows
    } else {
        Managed::Set
    }
}

/// A program that holds memory: all its processes together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Consumer {
    /// Its file's name without `.exe`, as the counters name it.
    pub name: String,
    /// How many processes it runs.
    pub processes: u32,
    /// Their private working sets together.
    pub bytes: u64,
    /// Its file, when this account may ask.
    pub path: Option<PathBuf>,
}

/// What the counters name that is no program of the person's: the
/// counters' own total, the idle process, and the store of compressed
/// memory (Task Manager counts it in the totals, not as a program).
const NOT_PROGRAMS: [&str; 3] = ["_total", "idle", "memory compression"];

/// The `n` programs holding the most memory, from each process's counter
/// instance (`brave`, `brave#1`, …) and its private working set.
pub fn consumers(processes: &[(String, u64)], n: usize) -> Vec<Consumer> {
    let mut by_name: BTreeMap<String, Consumer> = BTreeMap::new();
    for (instance, bytes) in processes {
        let name = instance.split('#').next().unwrap_or(instance);
        let key = name.to_lowercase();
        if name.is_empty() || NOT_PROGRAMS.contains(&key.as_str()) {
            continue;
        }
        let c = by_name.entry(key).or_insert_with(|| Consumer {
            name: name.to_owned(),
            processes: 0,
            bytes: 0,
            path: None,
        });
        c.processes += 1;
        c.bytes += bytes;
    }
    let mut all: Vec<Consumer> = by_name.into_values().collect();
    all.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
    all.truncate(n);
    all
}

/// What freeing memory did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Trimmed {
    /// What the processes' private working sets gave back together.
    pub freed: u64,
    /// How many processes were asked.
    pub processes: u32,
}

#[cfg(windows)]
pub use self::windows::{consumers_now, page_files, paging_files, trim, usage};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{Consumer, PageFile, Trimmed, Usage};
    use crate::pdh::{double, large, value, values, Query};
    use std::path::PathBuf;
    use windows::core::{w, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
    use windows::Win32::Security::{
        GetLengthSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Performance::{PDH_FMT_DOUBLE, PDH_FMT_LARGE};
    use windows::Win32::System::ProcessStatus::{
        EmptyWorkingSet, GetPerformanceInfo, K32EnumProcesses, K32GetProcessMemoryInfo,
        PERFORMANCE_INFORMATION, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX2,
    };
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_MULTI_SZ};
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
        QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_VM_READ,
    };

    /// The memory now.
    pub fn usage() -> Option<Usage> {
        let mut m = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: the structure with its size set, written by the call.
        unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
        let mut p = PERFORMANCE_INFORMATION::default();
        // SAFETY: the structure and its size, written by the call.
        unsafe {
            GetPerformanceInfo(
                &mut p,
                std::mem::size_of::<PERFORMANCE_INFORMATION>() as u32,
            )
        }
        .ok()?;
        let page = p.PageSize as u64;
        Some(Usage {
            total: m.ullTotalPhys,
            available: m.ullAvailPhys,
            committed: p.CommitTotal as u64 * page,
            commit_limit: p.CommitLimit as u64 * page,
            standby: standby(),
        })
    }

    /// The standby list: its three priorities together.
    fn standby() -> Option<u64> {
        let q = Query::open()?;
        let counters = [
            q.add(w!(r"\Memory\Standby Cache Reserve Bytes"))?,
            q.add(w!(r"\Memory\Standby Cache Normal Priority Bytes"))?,
            q.add(w!(r"\Memory\Standby Cache Core Bytes"))?,
        ];
        if !q.collect() {
            return None;
        }
        counters
            .iter()
            .map(|c| value(*c, PDH_FMT_LARGE).map(|v| large(&v)))
            .sum()
    }

    /// Each page file: how much of it is in use now and at most.
    pub fn page_files() -> Vec<PageFile> {
        let Some(q) = Query::open() else {
            return Vec::new();
        };
        let (Some(now), Some(peak)) = (
            q.add(w!(r"\Paging File(*)\% Usage")),
            q.add(w!(r"\Paging File(*)\% Usage Peak")),
        ) else {
            return Vec::new();
        };
        if !q.collect() {
            return Vec::new();
        }
        let peaks = values(peak, PDH_FMT_DOUBLE, double);
        values(now, PDH_FMT_DOUBLE, double)
            .into_iter()
            .filter(|(name, _)| name != "_Total")
            .map(|(name, usage)| {
                let peak = peaks
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map_or(usage, |(_, p)| *p);
                // The counters name it as the kernel does: `\??\C:\pagefile.sys`.
                let path = name.trim_start_matches(r"\??\").to_owned();
                let path = match path.get(..1) {
                    Some(l) => l.to_uppercase() + &path[1..],
                    None => path,
                };
                PageFile { path, usage, peak }
            })
            .collect()
    }

    /// The `PagingFiles` lines, read without rights.
    pub fn paging_files() -> Vec<String> {
        let key = w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Memory Management");
        let name = w!("PagingFiles");
        let mut size = 0u32;
        // SAFETY: a size probe of a value under HKLM; no buffer.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_MULTI_SZ,
                None,
                None,
                Some(&mut size),
            )
        };
        if rc != ERROR_SUCCESS || size == 0 {
            return Vec::new();
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        // SAFETY: a buffer of `size` bytes, written by the call.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                name,
                RRF_RT_REG_MULTI_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if rc != ERROR_SUCCESS {
            return Vec::new();
        }
        buf.split(|c| *c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }

    /// The `n` programs holding the most memory now.
    pub fn consumers_now(n: usize) -> Vec<Consumer> {
        let Some(q) = Query::open() else {
            return Vec::new();
        };
        let Some(c) = q.add(w!(r"\Process(*)\Working Set - Private")) else {
            return Vec::new();
        };
        if !q.collect() {
            return Vec::new();
        }
        let mut top = super::consumers(&values(c, PDH_FMT_LARGE, large), n);
        let running = processes();
        for c in &mut top {
            let file = format!("{}.exe", c.name.to_lowercase());
            c.path = running
                .iter()
                .filter(|(_, exe)| *exe == file)
                .find_map(|(pid, _)| image(*pid));
        }
        top
    }

    /// Every process now: its id and its file's name, in lowercase.
    fn processes() -> Vec<(u32, String)> {
        // SAFETY: a snapshot of the processes, closed below.
        let Ok(snap) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
            return Vec::new();
        };
        let mut all = Vec::new();
        let mut e = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: the snapshot and an entry with its size set.
        let mut more = unsafe { Process32FirstW(snap, &mut e) }.is_ok();
        while more {
            let len = e
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(e.szExeFile.len());
            all.push((
                e.th32ProcessID,
                String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase(),
            ));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snap, &mut e) }.is_ok();
        }
        // SAFETY: the snapshot opened above, closed once.
        unsafe {
            let _ = CloseHandle(snap);
        }
        all
    }

    /// A process's file, when this account may ask.
    fn image(pid: u32) -> Option<PathBuf> {
        // SAFETY: a handle closed below.
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        // SAFETY: the open handle; the buffer and its length.
        let got = unsafe {
            QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
        };
        close(h);
        got.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..len as usize],
        )))
    }

    fn close(h: HANDLE) {
        // SAFETY: a handle this module opened, closed once.
        unsafe {
            let _ = CloseHandle(h);
        }
    }

    /// A process's private working set.
    fn private(h: HANDLE) -> Option<u64> {
        let mut m = PROCESS_MEMORY_COUNTERS_EX2 {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32,
            ..Default::default()
        };
        // SAFETY: an open handle; the larger structure with its size, which
        // the call takes in place of the first.
        let ok = unsafe {
            K32GetProcessMemoryInfo(h, (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>(), m.cb)
        };
        ok.as_bool().then_some(m.PrivateWorkingSetSize as u64)
    }

    /// The account `process` runs as: its SID's bytes.
    fn owner(process: HANDLE) -> Option<Vec<u8>> {
        // SAFETY: the token is closed once; the buffer is as long as Windows
        // asked for and aligned for TOKEN_USER; the SID lies inside it.
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8)];
            let read = GetTokenInformation(
                token,
                TokenUser,
                Some(buf.as_mut_ptr().cast()),
                len,
                &mut len,
            );
            let _ = CloseHandle(token);
            read.ok()?;
            let user = &*buf.as_ptr().cast::<TOKEN_USER>();
            let sid = user.User.Sid;
            let n = GetLengthSid(sid) as usize;
            Some(std::slice::from_raw_parts(sid.0.cast::<u8>(), n).to_vec())
        }
    }

    /// Each process of this account gives back the memory it holds and is
    /// not using (`EmptyWorkingSet`); VANTA itself keeps its.
    pub fn trim() -> Trimmed {
        let mut ids = vec![0u32; 4096];
        let mut got = 0u32;
        // SAFETY: the buffer and its size in bytes; the count written.
        let ok = unsafe { K32EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut got) };
        if !ok.as_bool() {
            return Trimmed::default();
        }
        ids.truncate(got as usize / 4);
        // SAFETY: no arguments.
        let me = unsafe { GetCurrentProcessId() };
        // SAFETY: the pseudo handle needs no closing.
        let Some(account) = owner(unsafe { GetCurrentProcess() }) else {
            return Trimmed::default();
        };
        let mut done = Trimmed::default();
        for pid in ids.into_iter().filter(|p| *p != 0 && *p != me) {
            let access = PROCESS_QUERY_INFORMATION | PROCESS_VM_READ | PROCESS_SET_QUOTA;
            // SAFETY: a handle closed below; a process this account may not
            // change is not opened.
            let Ok(h) = (unsafe { OpenProcess(access, false, pid) }) else {
                continue;
            };
            // Only the person's own programs: Windows' and other accounts'
            // keep theirs, even when this one runs with rights.
            if owner(h).as_ref() != Some(&account) {
                close(h);
                continue;
            }
            let before = private(h);
            // SAFETY: the open handle, with the rights the call needs.
            if unsafe { EmptyWorkingSet(h) }.is_ok() {
                done.processes += 1;
                if let (Some(b), Some(a)) = (before, private(h)) {
                    done.freed += b.saturating_sub(a);
                }
            }
            close(h);
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn windows_or_a_hand_sets_the_page_file() {
        let m =
            |lines: &[&str]| managed(&lines.iter().map(|l| (*l).to_owned()).collect::<Vec<_>>());
        assert_eq!(m(&[r"?:\pagefile.sys"]), Managed::Windows);
        assert_eq!(m(&[r"C:\pagefile.sys 0 0"]), Managed::Windows);
        assert_eq!(m(&[r"C:\pagefile.sys"]), Managed::Windows);
        assert_eq!(m(&[r"C:\pagefile.sys 4096 8192"]), Managed::Set);
        assert_eq!(
            m(&[r"C:\pagefile.sys 0 0", r"D:\pagefile.sys 2048 2048"]),
            Managed::Set
        );
        assert_eq!(m(&[]), Managed::None);
        assert_eq!(m(&[""]), Managed::None);
    }

    #[test]
    fn a_programs_processes_count_together() {
        let p = |n: &str, mb: u64| (n.to_owned(), mb << 20);
        let top = consumers(
            &[
                p("_Total", 9000),
                p("Idle", 0),
                p("Memory Compression", 700),
                p("brave", 300),
                p("brave#1", 200),
                p("Brave#2", 100),
                p("MsMpEng", 180),
                p("dwm", 90),
                p("explorer", 120),
            ],
            3,
        );
        let names: Vec<(&str, u32, u64)> = top
            .iter()
            .map(|c| (c.name.as_str(), c.processes, c.bytes >> 20))
            .collect();
        assert_eq!(
            names,
            [("brave", 3, 600), ("MsMpEng", 1, 180), ("explorer", 1, 120)]
        );
    }

    #[test]
    fn use_is_what_is_not_available() {
        let u = Usage {
            total: 16 * GB,
            available: 6 * GB,
            committed: 14 * GB,
            commit_limit: 32 * GB,
            standby: Some(4 * GB),
        };
        assert_eq!(u.in_use(), 10 * GB);
        assert_eq!(u.load(), 63);
        assert_eq!(u.page_files(), 16 * GB);
        assert_eq!(Usage::default().load(), 0);
    }

    #[test]
    fn a_page_file_names_its_drive() {
        let f = |p: &str| PageFile {
            path: p.to_owned(),
            usage: 0.0,
            peak: 0.0,
        };
        assert_eq!(f(r"C:\pagefile.sys").drive(), Some('C'));
        assert_eq!(f(r"d:\pagefile.sys").drive(), Some('D'));
        assert_eq!(f("pagefile").drive(), None);
    }
}
