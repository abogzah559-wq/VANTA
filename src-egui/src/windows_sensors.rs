//! Readings Windows itself gives, with no driver of ours and no vendor
//! library: the processor's power from the Energy Meter Interface (Windows'
//! own processor driver publishes the package energy counter there), and a
//! graphics card's temperature and fan from the display driver's adapter
//! performance data (any vendor, Windows 10 1803 and later).
//!
//! Measured on a Core i5-14400F with an RTX 4070 SUPER: the card's
//! temperature is NVML's to the tenth of a degree, the fan's turns divided
//! by its top speed are NVML's percent, and the meter's package watts are
//! the counter PawnIO reads. The card's power comes only as a share of its
//! limit, with the limit nowhere to be read, so watts stay with NVML.
//!
//! `#![allow(unsafe_code)]`: a thin FFI shim over documented calls of
//! `gdi32`, `cfgmgr32` and `kernel32`; each `unsafe` block is one call on
//! buffers this module owns.
#![allow(unsafe_code)]

use std::ffi::c_void;

// ── The processor's power meter ──────────────────────────────────────────────

/// GUID_DEVICE_ENERGY_METER, {45BD8344-7ED6-49cf-A440-C276C933B053}.
const ENERGY_METER: [u8; 16] = [
    0x44, 0x83, 0xBD, 0x45, 0xD6, 0x7E, 0xcf, 0x49, 0xA4, 0x40, 0xC2, 0x76, 0xC9, 0x33, 0xB0, 0x53,
];
const IOCTL_EMI_GET_VERSION: u32 = 0x0022_4000;
const IOCTL_EMI_GET_METADATA_SIZE: u32 = 0x0022_4004;
const IOCTL_EMI_GET_METADATA: u32 = 0x0022_4008;
const IOCTL_EMI_GET_MEASUREMENT: u32 = 0x0022_400C;
const GENERIC_READ: u32 = 0x8000_0000;
const SHARE_READ_WRITE: u32 = 3;
const OPEN_EXISTING: u32 = 3;
const INVALID_HANDLE: isize = -1;
/// A reading older than this says nothing about now: the meter is read only
/// while something shows it, and the first one after a rest spans the rest.
const STALE_SECONDS: f64 = 10.0;

#[link(name = "cfgmgr32")]
extern "system" {
    fn CM_Get_Device_Interface_List_SizeW(
        len: *mut u32,
        class: *const [u8; 16],
        device: *const u16,
        flags: u32,
    ) -> u32;
    fn CM_Get_Device_Interface_ListW(
        class: *const [u8; 16],
        device: *const u16,
        buffer: *mut u16,
        len: u32,
        flags: u32,
    ) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const c_void,
        disposition: u32,
        flags: u32,
        template: *const c_void,
    ) -> isize;
    fn DeviceIoControl(
        handle: isize,
        code: u32,
        input: *const c_void,
        input_len: u32,
        output: *mut c_void,
        output_len: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

/// The processor's package power, from Windows' energy meter.
pub struct PowerMeter {
    handle: isize,
    /// How many channels the meter has, and which of them are packages.
    channels: usize,
    packages: Vec<usize>,
    /// The last reading: energy (picowatt-hours) and time (100 ns) summed
    /// over the packages.
    last: Option<(u64, u64)>,
}

impl PowerMeter {
    /// The first meter that counts a processor package, if the PC has one.
    pub fn open() -> Option<Self> {
        let paths = meter_paths();
        paths
            .split(|c| *c == 0)
            .filter(|p| !p.is_empty())
            .find_map(|path| {
                let mut name = path.to_vec();
                name.push(0);
                // SAFETY: `name` is a NUL-terminated path that outlives the call.
                let handle = unsafe {
                    CreateFileW(
                        name.as_ptr(),
                        GENERIC_READ,
                        SHARE_READ_WRITE,
                        std::ptr::null(),
                        OPEN_EXISTING,
                        0,
                        std::ptr::null(),
                    )
                };
                if handle == INVALID_HANDLE || handle == 0 {
                    return None;
                }
                let meter = Self::describe(handle);
                if meter.is_none() {
                    // SAFETY: the handle was opened above and is not kept.
                    unsafe { CloseHandle(handle) };
                }
                meter
            })
    }

    fn describe(handle: isize) -> Option<Self> {
        let mut version = 0u16;
        control(handle, IOCTL_EMI_GET_VERSION, bytes_of_mut(&mut version))?;
        let mut size = 0u32;
        control(handle, IOCTL_EMI_GET_METADATA_SIZE, bytes_of_mut(&mut size))?;
        let mut metadata = vec![0u8; usize::try_from(size).ok().filter(|s| *s <= 65_536)?];
        control(handle, IOCTL_EMI_GET_METADATA, &mut metadata)?;
        let names = channel_names(version, &metadata);
        let packages = package_channels(&names);
        (!packages.is_empty()).then_some(Self {
            handle,
            channels: names.len(),
            packages,
            last: None,
        })
    }

    /// The watts since the last call; `None` for the first call, after a
    /// long rest, and when the meter does not answer.
    pub fn read(&mut self) -> Option<f64> {
        let mut raw = vec![0u64; self.channels * 2];
        // SAFETY: a `u64` slice seen as its own bytes, for the call below.
        let bytes =
            unsafe { std::slice::from_raw_parts_mut(raw.as_mut_ptr().cast::<u8>(), raw.len() * 8) };
        control(self.handle, IOCTL_EMI_GET_MEASUREMENT, bytes)?;
        let now = self.packages.iter().fold((0u64, 0u64), |sum, i| {
            (sum.0.wrapping_add(raw[i * 2]), sum.1.max(raw[i * 2 + 1]))
        });
        let before = self.last.replace(now)?;
        watts(before, now)
    }
}

impl Drop for PowerMeter {
    fn drop(&mut self) {
        // SAFETY: the handle is this meter's own, closed once.
        unsafe { CloseHandle(self.handle) };
    }
}

/// Every energy meter's device path, each ending in a NUL.
fn meter_paths() -> Vec<u16> {
    let mut len = 0u32;
    // SAFETY: `len` is a valid out pointer; a null device means all devices.
    let sized =
        unsafe { CM_Get_Device_Interface_List_SizeW(&mut len, &ENERGY_METER, std::ptr::null(), 0) };
    if sized != 0 || len <= 1 {
        return Vec::new();
    }
    let mut buffer = vec![0u16; len as usize];
    // SAFETY: `buffer` has the `len` characters the call was told about.
    let listed = unsafe {
        CM_Get_Device_Interface_ListW(&ENERGY_METER, std::ptr::null(), buffer.as_mut_ptr(), len, 0)
    };
    if listed != 0 {
        return Vec::new();
    }
    buffer
}

fn bytes_of_mut<T: Copy>(value: &mut T) -> &mut [u8] {
    // SAFETY: a plain number seen as its own bytes for the length it has.
    unsafe { std::slice::from_raw_parts_mut(std::ptr::from_mut(value).cast(), size_of::<T>()) }
}

/// One read-only request to the meter, answered into `out`.
fn control(handle: isize, code: u32, out: &mut [u8]) -> Option<()> {
    let mut returned = 0u32;
    // SAFETY: `out` is writable for the length given, and no input is sent.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            code,
            std::ptr::null(),
            0,
            out.as_mut_ptr().cast(),
            u32::try_from(out.len()).ok()?,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(())
}

fn wide_text(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes(*c))
        .take_while(|c| *c != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

/// The names of a meter's channels from its metadata. Version 1 meters
/// have one channel; version 2 list them after the maker and the model
/// (two 16-character names, a revision and a count).
fn channel_names(version: u16, metadata: &[u8]) -> Vec<String> {
    if version < 2 {
        // unit (4), maker (32), model (32), revision (2), name size (2).
        return metadata.get(72..).map(wide_text).into_iter().collect();
    }
    let Some(count) = metadata
        .get(66..68)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
    else {
        return Vec::new();
    };
    let mut names = Vec::new();
    let mut at = 68usize;
    for _ in 0..count {
        // unit (4), name size (2), then the name.
        let Some(size) = metadata.get(at + 4..at + 6) else {
            break;
        };
        let size = usize::from(u16::from_le_bytes([size[0], size[1]]));
        let Some(name) = metadata.get(at + 6..at + 6 + size) else {
            break;
        };
        names.push(wide_text(name));
        at += 6 + size;
    }
    names
}

/// Which channels count a whole processor package ("RAPL_Package0_PKG").
fn package_channels(names: &[String]) -> Vec<usize> {
    names
        .iter()
        .enumerate()
        .filter(|(_, n)| n.to_ascii_uppercase().ends_with("_PKG"))
        .map(|(i, _)| i)
        .collect()
}

/// Watts between two readings of (picowatt-hours, 100 ns ticks).
fn watts(before: (u64, u64), now: (u64, u64)) -> Option<f64> {
    let seconds = now.1.checked_sub(before.1)? as f64 / 1e7;
    if seconds <= 0.0 || seconds > STALE_SECONDS {
        return None;
    }
    let watt_hours = now.0.checked_sub(before.0)? as f64 * 1e-12;
    Some(watt_hours * 3600.0 / seconds)
}

// ── A graphics card's temperature and fan ────────────────────────────────────

const KMTQAITYPE_ADAPTERPERFDATA: u32 = 62;
const KMTQAITYPE_ADAPTERPERFDATA_CAPS: u32 = 63;
const MOST_ADAPTERS: usize = 16;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct AdapterInfo {
    handle: u32,
    luid_low: u32,
    luid_high: i32,
    sources: u32,
    precise_present_regions: i32,
}

#[repr(C)]
struct EnumAdapters2 {
    count: u32,
    adapters: *mut AdapterInfo,
}

#[repr(C)]
struct QueryAdapterInfo {
    handle: u32,
    kind: u32,
    data: *mut c_void,
    size: u32,
}

/// D3DKMT_ADAPTER_PERFDATA.
#[repr(C)]
#[derive(Default)]
struct PerfData {
    physical_adapter: u32,
    memory_frequency: u64,
    max_memory_frequency: u64,
    max_memory_frequency_oc: u64,
    memory_bandwidth: u64,
    pcie_bandwidth: u64,
    fan_rpm: u32,
    /// Tenths of a percent of the card's power limit.
    power: u32,
    /// Tenths of a degree Celsius.
    temperature: u32,
    power_state_override: u8,
}

/// D3DKMT_ADAPTER_PERFDATACAPS.
#[repr(C)]
#[derive(Default)]
struct PerfCaps {
    physical_adapter: u32,
    max_memory_bandwidth: u64,
    max_pcie_bandwidth: u64,
    max_fan_rpm: u32,
    temperature_max: u32,
    temperature_warning: u32,
}

#[repr(C)]
struct CloseAdapter {
    handle: u32,
}

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters2(list: *mut EnumAdapters2) -> i32;
    fn D3DKMTQueryAdapterInfo(query: *mut QueryAdapterInfo) -> i32;
    fn D3DKMTCloseAdapter(close: *const CloseAdapter) -> i32;
}

/// A card's temperature (°C) and fan (percent of its top speed).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CardReading {
    pub temp: Option<f64>,
    pub fan: Option<f64>,
}

/// The first graphics card whose driver tells Windows its temperature.
pub struct CardSensors {
    handle: u32,
    max_fan_rpm: u32,
}

impl CardSensors {
    pub fn open() -> Option<Self> {
        let mut list = [AdapterInfo::default(); MOST_ADAPTERS];
        let mut all = EnumAdapters2 {
            count: MOST_ADAPTERS as u32,
            adapters: list.as_mut_ptr(),
        };
        // SAFETY: `list` has room for the count given.
        if unsafe { D3DKMTEnumAdapters2(&mut all) } != 0 {
            return None;
        }
        let found = &list[..(all.count as usize).min(MOST_ADAPTERS)];
        let chosen = found.iter().position(|a| {
            let mut data = PerfData::default();
            query(a.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut data) && data.temperature != 0
        });
        for (i, a) in found.iter().enumerate() {
            if Some(i) != chosen {
                close(a.handle);
            }
        }
        let handle = found[chosen?].handle;
        let mut caps = PerfCaps::default();
        let max_fan_rpm = if query(handle, KMTQAITYPE_ADAPTERPERFDATA_CAPS, &mut caps) {
            caps.max_fan_rpm
        } else {
            0
        };
        Some(Self {
            handle,
            max_fan_rpm,
        })
    }

    pub fn read(&self) -> Option<CardReading> {
        let mut data = PerfData::default();
        query(self.handle, KMTQAITYPE_ADAPTERPERFDATA, &mut data).then(|| CardReading {
            temp: (data.temperature != 0).then(|| f64::from(data.temperature) / 10.0),
            fan: fan_percent(data.fan_rpm, self.max_fan_rpm),
        })
    }
}

impl Drop for CardSensors {
    fn drop(&mut self) {
        close(self.handle);
    }
}

fn query<T>(handle: u32, kind: u32, data: &mut T) -> bool {
    let mut q = QueryAdapterInfo {
        handle,
        kind,
        data: std::ptr::from_mut(data).cast(),
        size: size_of::<T>() as u32,
    };
    // SAFETY: `data` is one of the plain records above, writable for `size`.
    unsafe { D3DKMTQueryAdapterInfo(&mut q) == 0 }
}

fn close(handle: u32) {
    // SAFETY: the handle came from D3DKMTEnumAdapters2 and is closed once.
    unsafe { D3DKMTCloseAdapter(&CloseAdapter { handle }) };
}

/// The fan's turns as a percent of its top speed; `None` when the driver
/// names no top speed.
fn fan_percent(rpm: u32, max_rpm: u32) -> Option<f64> {
    (max_rpm != 0).then(|| (f64::from(rpm) / f64::from(max_rpm) * 100.0).min(100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    }

    #[test]
    fn watts_come_from_the_energy_and_the_time_between_two_readings() {
        // 12 W for one second is 12/3600 Wh = 3.333e9 picowatt-hours.
        let w = watts((0, 0), (3_333_333_333, 10_000_000)).unwrap();
        assert!((w - 12.0).abs() < 0.01, "{w}");
        // Half a second at the same energy is twice the power.
        let w = watts((0, 0), (3_333_333_333, 5_000_000)).unwrap();
        assert!((w - 24.0).abs() < 0.01, "{w}");
    }

    #[test]
    fn a_reading_after_a_long_rest_or_a_counter_that_went_back_is_no_reading() {
        assert_eq!(watts((0, 0), (1, 0)), None);
        assert_eq!(watts((0, 0), (1, 600_000_000)), None);
        assert_eq!(watts((5, 0), (1, 10_000_000)), None);
        assert_eq!(watts((0, 9), (1, 1)), None);
    }

    #[test]
    fn a_version_two_meter_lists_its_channels() {
        let mut meta = vec![0u8; 66];
        meta.extend(2u16.to_le_bytes());
        for name in ["RAPL_Package0_PKG", "RAPL_Package0_PP0"] {
            let text = wide(name);
            meta.extend(0u32.to_le_bytes());
            meta.extend((text.len() as u16).to_le_bytes());
            meta.extend(text);
        }
        let names = channel_names(2, &meta);
        assert_eq!(names, ["RAPL_Package0_PKG", "RAPL_Package0_PP0"]);
        assert_eq!(package_channels(&names), [0]);
    }

    #[test]
    fn metadata_cut_short_gives_the_channels_that_are_whole() {
        let mut meta = vec![0u8; 66];
        meta.extend(2u16.to_le_bytes());
        let text = wide("RAPL_Package0_PKG");
        meta.extend(0u32.to_le_bytes());
        meta.extend((text.len() as u16).to_le_bytes());
        meta.extend(text);
        meta.extend([0u8; 3]);
        assert_eq!(channel_names(2, &meta), ["RAPL_Package0_PKG"]);
        assert!(channel_names(2, &meta[..40]).is_empty());
    }

    #[test]
    fn a_version_one_meter_has_one_channel() {
        let mut meta = vec![0u8; 72];
        meta.extend(wide("Battery"));
        assert_eq!(channel_names(1, &meta), ["Battery"]);
        assert!(package_channels(&channel_names(1, &meta)).is_empty());
    }

    /// On a PC with a meter and a card: `cargo test -- --ignored this_pc`.
    #[test]
    #[ignore = "reads this PC's own meter and card"]
    fn this_pc_gives_plausible_readings() {
        let mut meter = PowerMeter::open().expect("an energy meter");
        assert_eq!(meter.read(), None);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let w = meter.read().expect("watts");
        assert!((1.0..400.0).contains(&w), "{w} W");
        let card = CardSensors::open()
            .expect("a card")
            .read()
            .expect("a reading");
        let t = card.temp.expect("a temperature");
        assert!((10.0..110.0).contains(&t), "{t} C");
        println!("package {w:.1} W, card {t:.1} C, fan {:?} %", card.fan);
    }

    #[test]
    fn the_fan_is_a_percent_of_its_top_speed() {
        assert_eq!(fan_percent(1000, 0), None);
        let p = fan_percent(2456, 3400).unwrap();
        assert!((p - 72.2).abs() < 0.1, "{p}");
        assert_eq!(fan_percent(4000, 3400), Some(100.0));
    }
}
