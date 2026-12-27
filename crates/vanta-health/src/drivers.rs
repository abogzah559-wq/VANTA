//! The drivers of the graphics cards and of the sound, network and
//! chipset devices (`07` P7, GPU & drivers): each device's driver, who
//! provides it, its version and its date, as Device Manager shows them.
//! Read without rights from Windows' configuration manager.
//!
//! Only the computer's own devices: the ones Windows or a program makes
//! (a virtual network adapter, a Bluetooth profile, a software sound
//! device) are left out by the bus that names them. The chipset is the
//! system devices on the PCI bus.

use crate::battery::Day;

/// What a driver drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Graphics,
    Sound,
    Network,
    Chipset,
}

/// One device's driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Driver {
    pub kind: Kind,
    /// The device's name as Device Manager shows it.
    pub device: String,
    /// Who provides the driver, as Windows keeps it ("Intel Corporation").
    pub provider: String,
    pub version: String,
    /// Device Manager's Driver Date.
    pub date: Option<Day>,
}

impl Driver {
    /// One of the drivers that come with Windows (Microsoft's).
    pub fn windows_own(&self) -> bool {
        vendor(&self.provider) == "Microsoft"
    }
}

/// Device Manager's classes, by the first part of their GUIDs (Display
/// `4d36e968`, Media `4d36e96c`, Net `4d36e972`, System `4d36e97d`; the
/// rest of each is `e325-11ce-bfc1-08002be10318`).
pub fn kind(class: u32, enumerator: &str) -> Option<Kind> {
    let kind = match class {
        0x4d36_e968 => Kind::Graphics,
        0x4d36_e96c => Kind::Sound,
        0x4d36_e972 => Kind::Network,
        0x4d36_e97d => Kind::Chipset,
        _ => return None,
    };
    let fits = match kind {
        Kind::Chipset => enumerator.eq_ignore_ascii_case("PCI"),
        _ => hardware(enumerator),
    };
    fits.then_some(kind)
}

/// Whether a bus is one of the computer's own (PCI, USB, HD Audio, ACPI,
/// …) and not one where Windows or a program makes devices: `ROOT`,
/// software devices (`SW`, `SWD`, a GUID), Bluetooth's profiles.
pub fn hardware(enumerator: &str) -> bool {
    let e = enumerator.to_ascii_uppercase();
    !(e.is_empty()
        || e == "ROOT"
        || e == "SW"
        || e == "SWD"
        || e.starts_with("BTH")
        || e.starts_with('{'))
}

/// The maker a provider's name means: "Intel(R) Corporation", "INTEL" and
/// "Intel" are Intel; "Advanced Micro Devices, Inc." is AMD.
pub fn vendor(provider: &str) -> String {
    let first = provider
        .split(|c: char| c.is_whitespace() || c == ',')
        .find(|w| !w.is_empty())
        .unwrap_or("")
        .trim_end_matches("(R)")
        .trim_end_matches("(r)");
    let known = [
        ("intel", "Intel"),
        ("nvidia", "NVIDIA"),
        ("amd", "AMD"),
        ("ati", "AMD"),
        ("realtek", "Realtek"),
        ("microsoft", "Microsoft"),
        ("qualcomm", "Qualcomm"),
        ("mediatek", "MediaTek"),
        ("broadcom", "Broadcom"),
    ];
    if provider
        .to_ascii_lowercase()
        .starts_with("advanced micro devices")
    {
        return "AMD".into();
    }
    known
        .iter()
        .find(|(k, _)| first.eq_ignore_ascii_case(k))
        .map_or_else(|| provider.trim().to_owned(), |(_, v)| (*v).to_owned())
}

/// NVIDIA's own number for its driver, as its site and its control panel
/// give it: the last five digits of Windows' version ("31.0.15.5222" is
/// 552.22).
pub fn nvidia_number(version: &str) -> Option<String> {
    let parts: Vec<&str> = version.split('.').collect();
    let [.., third, fourth] = parts.as_slice() else {
        return None;
    };
    if fourth.len() != 4
        || !third
            .chars()
            .chain(fourth.chars())
            .all(|c| c.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{third}{fourth}");
    let five = digits.get(digits.len().checked_sub(5)?..)?;
    Some(format!("{}.{}", &five[..3], &five[3..]))
}

/// The date Intel gives its chipset files on purpose (18 July 1968), so
/// that Windows prefers any other driver for those devices.
pub const INTEL_PLACEHOLDER: Day = Day {
    year: 1968,
    month: 7,
    day: 18,
};

/// One maker's chipset drivers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chipset {
    pub vendor: String,
    /// The devices its drivers drive.
    pub devices: usize,
    /// The newest of them.
    pub newest: Driver,
}

/// The chipset drivers, one entry a maker, Windows' own left out; in
/// the order the makers come.
pub fn chipsets(drivers: &[Driver]) -> Vec<Chipset> {
    let mut out: Vec<Chipset> = Vec::new();
    for d in drivers
        .iter()
        .filter(|d| d.kind == Kind::Chipset && !d.windows_own())
    {
        let maker = vendor(&d.provider);
        match out.iter_mut().find(|c| c.vendor == maker) {
            Some(c) => {
                c.devices += 1;
                if d.date > c.newest.date {
                    c.newest = d.clone();
                }
            }
            None => out.push(Chipset {
                vendor: maker,
                devices: 1,
                newest: d.clone(),
            }),
        }
    }
    out
}

/// The day of a `FILETIME` (100-ns steps since 1601, UTC: Windows keeps
/// a driver's date at its midnight).
pub fn day_of(filetime: u64) -> Option<Day> {
    // 1601-01-01 to 1970-01-01.
    const TO_1970: i64 = 134_774;
    let days = i64::try_from(filetime / 864_000_000_000).ok()? - TO_1970;
    // Howard Hinnant's days-to-civil.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Some(Day {
        year: u16::try_from(year).ok()?,
        month: u8::try_from(month).ok()?,
        day: u8::try_from(day).ok()?,
    })
}

/// In order: graphics, sound, network, chipset; by name within each.
pub fn sort(drivers: &mut [Driver]) {
    drivers.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.device.cmp(&b.device)));
}

#[cfg(windows)]
pub use machine::read;

#[cfg(windows)]
#[allow(unsafe_code)]
mod machine {
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_DevNode_PropertyW, CM_Get_Device_ID_ListW, CM_Get_Device_ID_List_SizeW,
        CM_Locate_DevNodeW, CM_GETIDLIST_FILTER_PRESENT, CM_LOCATE_DEVNODE_NORMAL, CR_SUCCESS,
    };
    use windows::Win32::Devices::Properties::{
        DEVPKEY_Device_ClassGuid, DEVPKEY_Device_DriverDate, DEVPKEY_Device_DriverProvider,
        DEVPKEY_Device_DriverVersion, DEVPKEY_Device_EnumeratorName, DEVPKEY_NAME, DEVPROPTYPE,
    };
    use windows::Win32::Foundation::DEVPROPKEY;

    use super::{day_of, kind, sort, Driver};

    /// The part Device Manager's classes share (`e325-11ce-bfc1-08002be10318`).
    const CLASS_TAIL: (u16, u16, [u8; 8]) = (
        0xe325,
        0x11ce,
        [0xbf, 0xc1, 0x08, 0x00, 0x2b, 0xe1, 0x03, 0x18],
    );

    /// A property's bytes, or none.
    fn property(node: u32, key: &DEVPROPKEY) -> Option<Vec<u8>> {
        let mut kind = DEVPROPTYPE::default();
        let mut bytes = vec![0u8; 1024];
        let mut size = u32::try_from(bytes.len()).unwrap_or(0);
        // SAFETY: a buffer of `size` bytes that outlives the call.
        let read = unsafe {
            CM_Get_DevNode_PropertyW(node, key, &mut kind, Some(bytes.as_mut_ptr()), &mut size, 0)
        };
        (read == CR_SUCCESS).then(|| {
            bytes.truncate(size as usize);
            bytes
        })
    }

    fn text(node: u32, key: &DEVPROPKEY) -> String {
        let Some(bytes) = property(node, key) else {
            return String::new();
        };
        let wide: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|c| *c != 0)
            .collect();
        String::from_utf16_lossy(&wide).trim().to_owned()
    }

    /// The present devices' drivers that fit [`kind`]; a device with no
    /// driver (Device Manager's code 28) is System integrity's.
    pub fn read() -> Vec<Driver> {
        let mut out = Vec::new();
        // SAFETY: the list's size, then the list in a buffer of that size.
        let ids = unsafe {
            let mut len = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut len, PCWSTR::null(), CM_GETIDLIST_FILTER_PRESENT)
                != CR_SUCCESS
            {
                return out;
            }
            let mut ids = vec![0u16; len as usize];
            if CM_Get_Device_ID_ListW(PCWSTR::null(), &mut ids, CM_GETIDLIST_FILTER_PRESENT)
                != CR_SUCCESS
            {
                return out;
            }
            ids
        };
        for id in ids.split(|c| *c == 0).filter(|s| !s.is_empty()) {
            let mut z = id.to_vec();
            z.push(0);
            let mut node = 0u32;
            // SAFETY: a NUL-terminated id that outlives the call.
            if unsafe {
                CM_Locate_DevNodeW(&mut node, PCWSTR(z.as_ptr()), CM_LOCATE_DEVNODE_NORMAL)
            } != CR_SUCCESS
            {
                continue;
            }
            let Some(class) = property(node, &DEVPKEY_Device_ClassGuid)
                .filter(|b| b.len() == 16)
                .map(|b| GUID {
                    data1: u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                    data2: u16::from_le_bytes([b[4], b[5]]),
                    data3: u16::from_le_bytes([b[6], b[7]]),
                    data4: [b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]],
                })
                .filter(|g| (g.data2, g.data3, g.data4) == CLASS_TAIL)
            else {
                continue;
            };
            let class = class.data1;
            let Some(kind) = kind(class, &text(node, &DEVPKEY_Device_EnumeratorName)) else {
                continue;
            };
            let version = text(node, &DEVPKEY_Device_DriverVersion);
            if version.is_empty() {
                continue;
            }
            let date = property(node, &DEVPKEY_Device_DriverDate)
                .filter(|b| b.len() == 8)
                .and_then(|b| day_of(u64::from_le_bytes(b.try_into().ok()?)));
            out.push(Driver {
                kind,
                device: text(node, &DEVPKEY_NAME),
                provider: text(node, &DEVPKEY_Device_DriverProvider),
                version,
                date,
            });
        }
        sort(&mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn driver(
        kind: Kind,
        device: &str,
        provider: &str,
        version: &str,
        date: (u16, u8, u8),
    ) -> Driver {
        Driver {
            kind,
            device: device.into(),
            provider: provider.into(),
            version: version.into(),
            date: Some(Day {
                year: date.0,
                month: date.1,
                day: date.2,
            }),
        }
    }

    #[test]
    fn the_computer_s_own_devices_of_four_classes() {
        assert_eq!(kind(0x4d36_e968, "PCI"), Some(Kind::Graphics));
        assert_eq!(kind(0x4d36_e96c, "HDAUDIO"), Some(Kind::Sound));
        assert_eq!(kind(0x4d36_e96c, "INTELAUDIO"), Some(Kind::Sound));
        assert_eq!(kind(0x4d36_e96c, "USB"), Some(Kind::Sound));
        assert_eq!(kind(0x4d36_e972, "PCI"), Some(Kind::Network));
        assert_eq!(kind(0x4d36_e97d, "PCI"), Some(Kind::Chipset));
        // Made by Windows or a program.
        assert_eq!(kind(0x4d36_e96c, "SWD"), None);
        assert_eq!(kind(0x4d36_e96c, "ROOT"), None);
        assert_eq!(kind(0x4d36_e96c, "BTHHFENUM"), None);
        assert_eq!(kind(0x4d36_e972, "ROOT"), None);
        assert_eq!(kind(0x4d36_e972, "BTH"), None);
        assert_eq!(
            kind(0x4d36_e972, "{5D624F94-8850-40C3-A3FA-A4FD2080BAF3}"),
            None
        );
        assert_eq!(kind(0x4d36_e968, "SWD"), None);
        // The chipset: the system devices on the PCI bus only.
        assert_eq!(kind(0x4d36_e97d, "ACPI"), None);
        assert_eq!(kind(0x4d36_e97d, "ROOT"), None);
        // Other classes.
        assert_eq!(kind(0x6bdd_1fc6, "PCI"), None);
    }

    #[test]
    fn makers_by_their_providers_names() {
        for p in [
            "Intel",
            "INTEL",
            "Intel Corporation",
            "Intel(R) Corporation",
        ] {
            assert_eq!(vendor(p), "Intel", "{p}");
        }
        assert_eq!(vendor("Advanced Micro Devices, Inc."), "AMD");
        assert_eq!(vendor("AMD"), "AMD");
        assert_eq!(vendor("NVIDIA"), "NVIDIA");
        assert_eq!(vendor("Realtek Semiconductor Corp."), "Realtek");
        assert_eq!(vendor("Microsoft"), "Microsoft");
        assert_eq!(vendor("Quanta"), "Quanta");
        assert_eq!(vendor(" Maker "), "Maker");
        assert!(driver(Kind::Sound, "x", "Microsoft", "10.0", (2006, 6, 21)).windows_own());
    }

    #[test]
    fn nvidia_s_own_number() {
        assert_eq!(nvidia_number("31.0.15.5222").as_deref(), Some("552.22"));
        assert_eq!(nvidia_number("32.0.15.6094").as_deref(), Some("560.94"));
        assert_eq!(nvidia_number("26.21.14.4112").as_deref(), Some("441.12"));
        assert_eq!(nvidia_number("4.13.0.0"), None);
        assert_eq!(nvidia_number("1.2"), None);
        assert_eq!(nvidia_number(""), None);
    }

    #[test]
    fn a_driver_s_date_is_its_day() {
        // 2019-10-24 00:00 UTC, as Windows keeps it.
        let ft = (1_571_875_200 + 11_644_473_600) * 10_000_000u64;
        assert_eq!(
            day_of(ft),
            Some(Day {
                year: 2019,
                month: 10,
                day: 24
            })
        );
        let ft = (11_644_473_600 - 45_964_800) * 10_000_000u64;
        assert_eq!(day_of(ft), Some(INTEL_PLACEHOLDER));
        assert_eq!(
            day_of(11_644_473_600 * 10_000_000),
            Some(Day {
                year: 1970,
                month: 1,
                day: 1
            })
        );
    }

    #[test]
    fn a_maker_s_chipset_drivers_are_one_entry() {
        let drivers = vec![
            driver(
                Kind::Graphics,
                "Card",
                "NVIDIA",
                "31.0.15.5222",
                (2024, 3, 1),
            ),
            driver(
                Kind::Chipset,
                "Root Port",
                "INTEL",
                "10.1.27.2",
                (1968, 7, 18),
            ),
            driver(
                Kind::Chipset,
                "Management Engine",
                "Intel",
                "2406.5.5.0",
                (2024, 2, 8),
            ),
            driver(
                Kind::Chipset,
                "Serial IO",
                "Intel Corporation",
                "30.100.1929.1",
                (2019, 7, 15),
            ),
            driver(
                Kind::Chipset,
                "Host bridge",
                "Microsoft",
                "10.0.26100.1",
                (2006, 6, 21),
            ),
            driver(
                Kind::Chipset,
                "SMBus",
                "Advanced Micro Devices, Inc.",
                "5.12.0.38",
                (2021, 1, 5),
            ),
        ];
        let c = chipsets(&drivers);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].vendor, "Intel");
        assert_eq!(c[0].devices, 3);
        assert_eq!(c[0].newest.version, "2406.5.5.0");
        assert_eq!(c[1].vendor, "AMD");
        assert_eq!(c[1].devices, 1);
        // Intel's placeholder alone.
        let c = chipsets(&drivers[1..2]);
        assert_eq!(c[0].newest.date, Some(INTEL_PLACEHOLDER));
        // Windows' own only: none.
        assert!(chipsets(&drivers[4..5]).is_empty());
    }

    #[test]
    fn drivers_in_the_card_s_order() {
        let mut d = vec![
            driver(Kind::Chipset, "A", "Intel", "1", (2020, 1, 1)),
            driver(Kind::Network, "Wi-Fi", "Intel", "1", (2020, 1, 1)),
            driver(Kind::Graphics, "Z card", "NVIDIA", "1", (2020, 1, 1)),
            driver(Kind::Graphics, "A card", "Intel", "1", (2020, 1, 1)),
            driver(Kind::Sound, "Audio", "Realtek", "1", (2020, 1, 1)),
        ];
        sort(&mut d);
        let names: Vec<&str> = d.iter().map(|d| d.device.as_str()).collect();
        assert_eq!(names, ["A card", "Z card", "Audio", "Wi-Fi", "A"]);
    }
}
