//! Battery (`07` P7): what the battery holds full against what it held
//! new (its wear), how many times it has been charged through, how fast it
//! charges or runs down, and a summary of Windows' battery report.
//!
//! Each battery is read as Windows' own battery report reads it, from the
//! battery class driver (`IOCTL_BATTERY_QUERY_INFORMATION` and
//! `IOCTL_BATTERY_QUERY_STATUS` on the battery's device), without rights.
//! The report (`powercfg /batteryreport /xml`, no rights either) adds what
//! only Windows keeps: the capacity it first recorded and how long a full
//! charge lasted, as it measured on battery. Its XML is written to a file
//! of VANTA's own, read here ([`parse`]) and deleted.

use std::time::Duration;

/// What the battery is made of, as its firmware names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chemistry {
    LithiumIon,
    LithiumPolymer,
    NickelMetalHydride,
    NickelCadmium,
    LeadAcid,
    /// A name Windows does not list, as given.
    Other(String),
}

impl Chemistry {
    /// `BATTERY_INFORMATION.Chemistry`'s four characters (Windows lists
    /// "PbAc", "LION" or "Li-I", "NiCd", "NiMH", "NiZn", "RAM"; makers
    /// also write "LiP").
    pub fn from_code(code: &str) -> Option<Chemistry> {
        let code = code.trim_matches(|c: char| c == '\0' || c.is_whitespace());
        if code.is_empty() {
            return None;
        }
        Some(match code.to_ascii_uppercase().as_str() {
            "LION" | "LI-I" | "LI-ION" | "LIO" => Chemistry::LithiumIon,
            "LIP" | "LIPO" | "LI-P" => Chemistry::LithiumPolymer,
            "NIMH" => Chemistry::NickelMetalHydride,
            "NICD" => Chemistry::NickelCadmium,
            "PBAC" => Chemistry::LeadAcid,
            _ => Chemistry::Other(code.to_owned()),
        })
    }
}

/// Where the power comes from now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    /// Plugged in and charging.
    Charging,
    /// Plugged in, not charging (full, or held below full).
    PluggedIn,
    /// Running on the battery.
    Discharging,
    Unknown,
}

impl Power {
    /// `BATTERY_STATUS.PowerState`'s bits.
    pub fn from_state(state: u32) -> Power {
        const ON_LINE: u32 = 1;
        const DISCHARGING: u32 = 2;
        const CHARGING: u32 = 4;
        if state & CHARGING != 0 {
            Power::Charging
        } else if state & DISCHARGING != 0 {
            Power::Discharging
        } else if state & ON_LINE != 0 {
            Power::PluggedIn
        } else {
            Power::Unknown
        }
    }
}

/// One battery of the computer.
#[derive(Debug, Clone, PartialEq)]
pub struct Battery {
    /// Its name, as its firmware gives it; empty when it gives none.
    pub name: String,
    /// Its maker, as its firmware gives it; empty when it gives none.
    pub maker: String,
    pub chemistry: Option<Chemistry>,
    /// Whether the capacities are milliwatt-hours; when not, they are
    /// relative units of the battery's own, and only their ratio says
    /// anything.
    pub in_mwh: bool,
    /// What it held new.
    pub design: u32,
    /// What it holds when full now.
    pub full: u32,
    /// How many times it has been charged through; none when the battery
    /// does not count.
    pub cycles: Option<u32>,
    /// What it holds now.
    pub now: Option<u32>,
    /// Milliwatts: going in while it charges, out (negative) while it runs
    /// down; none when the battery does not say.
    pub rate: Option<i32>,
    /// Millivolts.
    pub voltage: Option<u32>,
    pub power: Power,
}

impl Battery {
    /// What it has lost of what it held new, in percent (none when the
    /// battery gives no design capacity). A battery that holds more than
    /// its design has lost nothing.
    pub fn wear(&self) -> Option<f64> {
        if self.design == 0 || self.full == 0 {
            return None;
        }
        let lost = 100.0 * (1.0 - f64::from(self.full) / f64::from(self.design));
        Some(lost.max(0.0))
    }

    /// How full it is now, in percent of what it holds full.
    pub fn charge(&self) -> Option<f64> {
        let now = self.now?;
        (self.full > 0).then(|| (100.0 * f64::from(now) / f64::from(self.full)).min(100.0))
    }
}

/// A day, as Windows' report gives it (its local date).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    pub year: u16,
    /// 1 to 12.
    pub month: u8,
    pub day: u8,
}

impl Day {
    /// "2022-03-21T12:36:03" (or the date alone).
    pub fn parse(text: &str) -> Option<Day> {
        let date = text.trim().get(..10)?;
        let mut parts = date.split('-');
        let year = parts.next()?.parse().ok()?;
        let month: u8 = parts.next()?.parse().ok()?;
        let day: u8 = parts.next()?.parse().ok()?;
        ((1..=12).contains(&month) && (1..=31).contains(&day)).then_some(Day { year, month, day })
    }
}

/// What Windows' battery report says beyond the battery's own figures.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    /// The capacity when full Windows first recorded for this battery, and
    /// the day that record began (after the last time it saw the battery
    /// changed).
    pub first: Option<(Day, u32)>,
    /// How long a full charge lasts, as Windows measured on battery in the
    /// latest period it did: now, and as it would have new; and the day
    /// that period ended.
    pub life: Option<Life>,
}

/// A full charge's time in use, as Windows measured it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Life {
    pub full: Duration,
    pub design: Duration,
    pub until: Day,
}

/// An ISO 8601 duration as Windows writes it: "P1DT14H18M17S",
/// "PT8H39M44S", "PT0S".
pub fn duration(text: &str) -> Option<Duration> {
    let rest = text.trim().strip_prefix('P')?;
    let (date, time) = match rest.split_once('T') {
        Some((d, t)) => (d, t),
        None => (rest, ""),
    };
    let mut seconds = 0.0_f64;
    let mut take = |part: &str, units: &[(char, f64)]| -> Option<()> {
        let mut number = String::new();
        for c in part.chars() {
            if c.is_ascii_digit() || c == '.' {
                number.push(c);
                continue;
            }
            let (_, size) = units.iter().find(|(u, _)| *u == c)?;
            seconds += number.parse::<f64>().ok()? * size;
            number.clear();
        }
        number.is_empty().then_some(())
    };
    take(date, &[('W', 604_800.0), ('D', 86_400.0)])?;
    take(time, &[('H', 3_600.0), ('M', 60.0), ('S', 1.0)])?;
    Some(Duration::from_secs_f64(seconds))
}

/// Windows' battery report, as `powercfg /batteryreport /xml` writes it.
pub fn parse(xml: &str) -> Option<Report> {
    let xml = xml.trim_start_matches('\u{feff}');
    let doc = roxmltree::Document::parse(xml).ok()?;
    let root = doc.root_element();
    if root.tag_name().name() != "BatteryReport" {
        return None;
    }
    let history = root
        .children()
        .find(|n| n.has_tag_name(("http://schemas.microsoft.com/battery/2012", "History")))
        .or_else(|| root.children().find(|n| n.tag_name().name() == "History"));
    let entries: Vec<roxmltree::Node> = history
        .map(|h| {
            h.children()
                .filter(|n| n.tag_name().name() == "HistoryEntry")
                .collect()
        })
        .unwrap_or_default();
    // This battery's records: those since Windows last saw it changed.
    let since = entries
        .iter()
        .rposition(|e| e.attribute("BatteryChanged") == Some("1"))
        .unwrap_or(0);
    let own = &entries[since..];
    let number = |e: &roxmltree::Node, name: &str| -> Option<u32> {
        e.attribute(name)?.trim().parse().ok().filter(|v| *v > 0)
    };
    let first = own.iter().find_map(|e| {
        let day = Day::parse(e.attribute("LocalStartDate")?)?;
        Some((day, number(e, "FullChargeCapacity")?))
    });
    let life = own.iter().rev().find_map(|e| {
        let full = duration(e.attribute("EstimatedFullChargeActiveTime")?)?;
        let design = duration(e.attribute("EstimatedDesignActiveTime")?)?;
        let until = Day::parse(e.attribute("LocalEndDate")?)?;
        (!full.is_zero() && !design.is_zero()).then_some(Life {
            full,
            design,
            until,
        })
    });
    Some(Report { first, life })
}

#[cfg(windows)]
pub use self::windows::{read, report};

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{Battery, Chemistry, Power, Report};
    use std::mem::size_of;
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use windows::core::{HSTRING, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
        CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_SUCCESS,
    };
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Power::{
        BatteryDeviceName, BatteryInformation, BatteryManufactureName, BATTERY_CAPACITY_RELATIVE,
        BATTERY_INFORMATION, BATTERY_QUERY_INFORMATION, BATTERY_QUERY_INFORMATION_LEVEL,
        BATTERY_STATUS, BATTERY_SYSTEM_BATTERY, BATTERY_UNKNOWN_CAPACITY, BATTERY_UNKNOWN_RATE,
        BATTERY_UNKNOWN_VOLTAGE, BATTERY_WAIT_STATUS, GUID_DEVICE_BATTERY,
        IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_STATUS, IOCTL_BATTERY_QUERY_TAG,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    /// `CREATE_NO_WINDOW`.
    const NO_WINDOW: u32 = 0x0800_0000;
    /// The longest name a battery gives, in UTF-16 units.
    const NAME_ROOM: usize = 256;

    /// A handle that closes itself.
    struct Handle(HANDLE);

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: a handle this module opened, closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// The system batteries Windows sees (a UPS is left out).
    pub fn read() -> Vec<Battery> {
        paths().iter().filter_map(|p| one(p)).collect()
    }

    /// Each battery device's path.
    fn paths() -> Vec<String> {
        let mut len = 0u32;
        // SAFETY: an out-length on this frame.
        let got = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &GUID_DEVICE_BATTERY,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if got != CR_SUCCESS || len <= 1 {
            return Vec::new();
        }
        let mut list = vec![0u16; len as usize];
        // SAFETY: the buffer is as long as Windows asked for.
        let got = unsafe {
            CM_Get_Device_Interface_ListW(
                &GUID_DEVICE_BATTERY,
                PCWSTR::null(),
                &mut list,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if got != CR_SUCCESS {
            return Vec::new();
        }
        list.split(|c| *c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect()
    }

    /// `code` asked of `h` with `input`, filling `output`; whether it did.
    fn ask<I, O>(h: &Handle, code: u32, input: &I, output: &mut O) -> Option<u32> {
        let mut got = 0u32;
        // SAFETY: both are plain records of this frame, their sizes given.
        unsafe {
            DeviceIoControl(
                h.0,
                code,
                Some(std::ptr::from_ref(input).cast()),
                size_of::<I>() as u32,
                Some(std::ptr::from_mut(output).cast()),
                size_of::<O>() as u32,
                Some(&mut got),
                None,
            )
        }
        .ok()
        .map(|()| got)
    }

    fn one(path: &str) -> Option<Battery> {
        let name = HSTRING::from(path);
        // SAFETY: a name that outlives the call.
        let h = unsafe {
            CreateFileW(
                PCWSTR(name.as_ptr()),
                GENERIC_READ.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        }
        .ok()
        .map(Handle)?;
        // No wait: the tag of the battery there now.
        let mut tag = 0u32;
        ask(&h, IOCTL_BATTERY_QUERY_TAG, &0u32, &mut tag)?;
        if tag == 0 {
            return None;
        }
        let query = |level: BATTERY_QUERY_INFORMATION_LEVEL| BATTERY_QUERY_INFORMATION {
            BatteryTag: tag,
            InformationLevel: level,
            AtRate: 0,
        };
        let mut info = BATTERY_INFORMATION::default();
        ask(
            &h,
            IOCTL_BATTERY_QUERY_INFORMATION,
            &query(BatteryInformation),
            &mut info,
        )?;
        if info.Capabilities & BATTERY_SYSTEM_BATTERY == 0 {
            return None;
        }
        let text = |level| -> String {
            let mut room = [0u16; NAME_ROOM];
            match ask(
                &h,
                IOCTL_BATTERY_QUERY_INFORMATION,
                &query(level),
                &mut room,
            ) {
                Some(bytes) => {
                    let units = (bytes as usize / 2).min(NAME_ROOM);
                    let s = &room[..units];
                    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
                    String::from_utf16_lossy(&s[..end]).trim().to_owned()
                }
                None => String::new(),
            }
        };
        let wait = BATTERY_WAIT_STATUS {
            BatteryTag: tag,
            ..Default::default()
        };
        let mut status = BATTERY_STATUS::default();
        let status = ask(&h, IOCTL_BATTERY_QUERY_STATUS, &wait, &mut status).map(|_| status);
        let chemistry = String::from_utf8_lossy(&info.Chemistry).into_owned();
        Some(Battery {
            name: text(BatteryDeviceName),
            maker: text(BatteryManufactureName),
            chemistry: Chemistry::from_code(&chemistry),
            in_mwh: info.Capabilities & BATTERY_CAPACITY_RELATIVE == 0,
            design: info.DesignedCapacity,
            full: info.FullChargedCapacity,
            cycles: (info.CycleCount > 0).then_some(info.CycleCount),
            now: status
                .map(|s| s.Capacity)
                .filter(|c| *c != BATTERY_UNKNOWN_CAPACITY),
            rate: status
                .map(|s| s.Rate)
                .filter(|r| *r as u32 != BATTERY_UNKNOWN_RATE),
            voltage: status
                .map(|s| s.Voltage)
                .filter(|v| *v != BATTERY_UNKNOWN_VOLTAGE && *v > 0),
            power: status.map_or(Power::Unknown, |s| Power::from_state(s.PowerState)),
        })
    }

    /// Windows' battery report, read and deleted (none when `powercfg`
    /// cannot write it).
    pub fn report() -> Option<Report> {
        let root = std::env::var_os("SystemRoot")?;
        let exe = PathBuf::from(root).join(r"System32\powercfg.exe");
        let file = std::env::temp_dir().join(format!("vanta-battery-{}.xml", std::process::id()));
        let ran = std::process::Command::new(exe)
            .arg("/batteryreport")
            .arg("/xml")
            .arg("/output")
            .arg(&file)
            .creation_flags(NO_WINDOW)
            .output()
            .ok()
            .filter(|o| o.status.success());
        let text = ran.and_then(|_| std::fs::read(&file).ok());
        let _ = std::fs::remove_file(&file);
        super::parse(&String::from_utf8_lossy(&text?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn battery(design: u32, full: u32, now: Option<u32>) -> Battery {
        Battery {
            name: String::new(),
            maker: String::new(),
            chemistry: None,
            in_mwh: true,
            design,
            full,
            cycles: None,
            now,
            rate: None,
            voltage: None,
            power: Power::Unknown,
        }
    }

    #[test]
    fn wear_is_what_it_lost_of_what_it_held_new() {
        let b = battery(55_237, 50_867, Some(25_433));
        assert!((b.wear().unwrap() - 7.911).abs() < 0.01);
        assert!((b.charge().unwrap() - 50.0).abs() < 0.01);
        // More than new: nothing lost.
        assert_eq!(battery(50_000, 51_000, None).wear(), Some(0.0));
        assert_eq!(battery(0, 51_000, None).wear(), None);
        assert_eq!(battery(50_000, 0, Some(1)).charge(), None);
        // Never past full.
        assert_eq!(battery(50_000, 40_000, Some(41_000)).charge(), Some(100.0));
    }

    #[test]
    fn chemistry_by_its_code() {
        assert_eq!(Chemistry::from_code("LION"), Some(Chemistry::LithiumIon));
        assert_eq!(Chemistry::from_code("Li-I"), Some(Chemistry::LithiumIon));
        assert_eq!(
            Chemistry::from_code("LiP\0"),
            Some(Chemistry::LithiumPolymer)
        );
        assert_eq!(
            Chemistry::from_code("NiMH"),
            Some(Chemistry::NickelMetalHydride)
        );
        assert_eq!(Chemistry::from_code("PbAc"), Some(Chemistry::LeadAcid));
        assert_eq!(
            Chemistry::from_code("XYZ "),
            Some(Chemistry::Other("XYZ".to_owned()))
        );
        assert_eq!(Chemistry::from_code("\0\0\0\0"), None);
    }

    #[test]
    fn power_by_its_state() {
        assert_eq!(Power::from_state(1 | 4), Power::Charging);
        assert_eq!(Power::from_state(2), Power::Discharging);
        assert_eq!(Power::from_state(1), Power::PluggedIn);
        assert_eq!(Power::from_state(0), Power::Unknown);
    }

    #[test]
    fn durations_as_windows_writes_them() {
        assert_eq!(
            duration("P1DT14H18M17S"),
            Some(Duration::from_secs(86_400 + 14 * 3_600 + 18 * 60 + 17))
        );
        assert_eq!(
            duration("PT8H39M44S"),
            Some(Duration::from_secs(8 * 3_600 + 39 * 60 + 44))
        );
        assert_eq!(duration("PT0S"), Some(Duration::ZERO));
        assert_eq!(duration("PT1.5S"), Some(Duration::from_millis(1_500)));
        assert_eq!(duration("8H"), None);
        assert_eq!(duration("PT8X"), None);
        assert_eq!(duration("PT8"), None);
    }

    /// Made up in the shape `powercfg /batteryreport /xml` writes (no
    /// machine's names or numbers).
    const REPORT: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>
<?xml-stylesheet type='text/xsl' href='C:\\battery-stylesheet.xsl'?>
<BatteryReport xmlns=\"http://schemas.microsoft.com/battery/2012\">
  <Batteries><Battery><DesignCapacity>50000</DesignCapacity><FullChargeCapacity>45000</FullChargeCapacity><CycleCount>300</CycleCount></Battery></Batteries>
  <History>
    <HistoryEntry LocalStartDate=\"2020-01-02T10:00:00\" LocalEndDate=\"2020-01-09T10:00:00\" FullChargeCapacity=\"49000\" EstimatedFullChargeActiveTime=\"PT5H\" EstimatedDesignActiveTime=\"PT5H6M\" BatteryChanged=\"0\" />
    <HistoryEntry LocalStartDate=\"2021-05-01T10:00:00\" LocalEndDate=\"2021-05-08T10:00:00\" FullChargeCapacity=\"50100\" EstimatedFullChargeActiveTime=\"PT0S\" EstimatedDesignActiveTime=\"PT0S\" BatteryChanged=\"1\" />
    <HistoryEntry LocalStartDate=\"2021-05-08T10:00:00\" LocalEndDate=\"2021-05-15T10:00:00\" FullChargeCapacity=\"50050\" EstimatedFullChargeActiveTime=\"PT7H30M\" EstimatedDesignActiveTime=\"PT7H29M\" BatteryChanged=\"0\" />
    <HistoryEntry LocalStartDate=\"2024-11-30T00:00:00\" LocalEndDate=\"2024-12-01T23:59:59\" FullChargeCapacity=\"45000\" EstimatedFullChargeActiveTime=\"PT6H\" EstimatedDesignActiveTime=\"PT6H40M\" BatteryChanged=\"0\" />
    <HistoryEntry LocalStartDate=\"2024-12-02T00:00:00\" LocalEndDate=\"2024-12-02T23:59:59\" FullChargeCapacity=\"45000\" EstimatedFullChargeActiveTime=\"PT0S\" EstimatedDesignActiveTime=\"PT0S\" BatteryChanged=\"0\" />
  </History>
</BatteryReport>";

    #[test]
    fn the_report_gives_this_batterys_first_record_and_its_latest_life() {
        let r = parse(REPORT).unwrap();
        // The records before the battery was changed are another's.
        assert_eq!(
            r.first,
            Some((
                Day {
                    year: 2021,
                    month: 5,
                    day: 1
                },
                50_100
            ))
        );
        // The latest period Windows measured a charge's life in.
        let life = r.life.unwrap();
        assert_eq!(life.full, Duration::from_secs(6 * 3_600));
        assert_eq!(life.design, Duration::from_secs(6 * 3_600 + 40 * 60));
        assert_eq!(
            life.until,
            Day {
                year: 2024,
                month: 12,
                day: 1
            }
        );
        // No history: nothing beyond the battery's own figures.
        let bare = "<BatteryReport xmlns=\"http://schemas.microsoft.com/battery/2012\"><Batteries/></BatteryReport>";
        assert_eq!(parse(bare), Some(Report::default()));
        assert_eq!(parse("<Other/>"), None);
        assert_eq!(parse("not xml"), None);
    }

    #[test]
    fn days_from_the_reports_dates() {
        assert_eq!(
            Day::parse("2022-03-21T12:36:03"),
            Some(Day {
                year: 2022,
                month: 3,
                day: 21
            })
        );
        assert_eq!(Day::parse("2022-13-01"), None);
        assert_eq!(Day::parse("2022"), None);
    }
}
