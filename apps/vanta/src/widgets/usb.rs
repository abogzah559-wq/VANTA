//! Drives that can be taken out: USB sticks and external USB disks, and
//! Windows' own "safely remove". Read when the panel shows them, never
//! watched.
//!
//! The way Windows' own sample does it: the drive's letter → its volume →
//! which disk it is on (and whether that disk is on the USB bus) → that
//! disk's device → its parent, the USB device → Windows is asked to eject
//! it. Nothing is forced: a drive with a file open says no, and that is
//! what the user is told. No administrator rights are needed.
//!
//! Adapted from Lucent's `win32/usb.rs` (MIT, © Ayoub-Yone).

/// A drive that can be removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    /// The device to eject, by Windows' name for it.
    pub id: String,
    /// "E:".
    pub letter: String,
    /// The volume's label, or else the disk's own name.
    pub label: String,
    pub free: u64,
    pub total: u64,
}

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;

/// Whether a drive is listed: removable media, or a fixed disk on the USB
/// bus (an external disk); never the drive Windows is on.
pub fn is_listed(drive_type: u32, usb_bus: bool, is_system: bool) -> bool {
    !is_system && (drive_type == DRIVE_REMOVABLE || (drive_type == DRIVE_FIXED && usb_bus))
}

/// Whether the device a disk hangs from is one to eject: a USB device,
/// by Windows' name for it. A disk whose parent is anything else (a card
/// reader built into the PC, a disk controller) is left alone: asking
/// Windows to eject that would take away more than the drive.
pub fn is_usb_device(id: &str) -> bool {
    id.get(..4)
        .is_some_and(|head| head.eq_ignore_ascii_case(r"USB\"))
}

/// A size as it is read: "14.9 GB", "512 MB".
pub fn size(bytes: u64) -> String {
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB * 1024.0 {
        format!("{:.1} TB", b / GB / 1024.0)
    } else if b >= GB {
        format!("{:.1} GB", b / GB)
    } else {
        format!("{:.0} MB", b / (1024.0 * 1024.0))
    }
}

/// The drives that can be removed now.
pub fn list() -> Vec<Drive> {
    #[cfg(windows)]
    {
        win::scan().into_iter().map(|(d, _)| d).collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

/// Why a drive was not ejected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// It is not connected any more.
    Gone,
    /// Something on it is open.
    InUse,
}

/// Asks Windows to make the drive safe to remove. `id` must be one of the
/// drives listed right now.
pub fn eject(id: &str) -> Result<(), Refused> {
    #[cfg(windows)]
    {
        win::eject(id)
    }
    #[cfg(not(windows))]
    {
        let _ = id;
        Err(Refused::Gone)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls, each with its reason beside it.
mod win {
    use super::{is_listed, Drive, Refused, DRIVE_FIXED, DRIVE_REMOVABLE};
    use std::mem::size_of;
    use windows::core::PCWSTR;
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        CM_Get_Device_IDW, CM_Get_Parent, CM_Request_Device_EjectW, PNP_VetoTypeUnknown,
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, SetupDiGetDeviceRegistryPropertyW, CR_SUCCESS,
        DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, PNP_VETO_TYPE, SPDRP_FRIENDLYNAME,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W, SP_DEVINFO_DATA,
    };
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        BusTypeUsb, CreateFileW, GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
        GetVolumeInformationW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows::Win32::System::Ioctl::{
        PropertyStandardQuery, StorageDeviceProperty, GUID_DEVINTERFACE_DISK,
        IOCTL_STORAGE_GET_DEVICE_NUMBER, IOCTL_STORAGE_QUERY_PROPERTY, STORAGE_DEVICE_DESCRIPTOR,
        STORAGE_DEVICE_NUMBER, STORAGE_PROPERTY_QUERY,
    };
    use windows::Win32::System::IO::DeviceIoControl;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn from_wide(units: &[u16]) -> String {
        let len = units.iter().position(|c| *c == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..len])
    }

    /// A volume or disk, open until dropped.
    struct Opened(HANDLE);

    impl Drop for Opened {
        fn drop(&mut self) {
            // SAFETY: a handle opened by `open`.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    /// Opened with no rights at all: enough to ask what it is, and it
    /// never locks the volume.
    fn open(path: PCWSTR) -> Option<Opened> {
        // SAFETY: a NUL-terminated path of the caller's.
        unsafe {
            CreateFileW(
                path,
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
            .ok()
            .map(Opened)
        }
    }

    /// Which disk `handle` (a volume or a disk) is.
    fn disk_number(handle: HANDLE) -> Option<u32> {
        let mut number = STORAGE_DEVICE_NUMBER::default();
        let mut returned = 0u32;
        // SAFETY: an out-structure of the size passed.
        unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_GET_DEVICE_NUMBER,
                None,
                0,
                Some(std::ptr::from_mut(&mut number).cast()),
                size_of::<STORAGE_DEVICE_NUMBER>() as u32,
                Some(&mut returned),
                None,
            )
            .ok()?;
        }
        Some(number.DeviceNumber)
    }

    fn on_usb_bus(handle: HANDLE) -> bool {
        let query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceProperty,
            QueryType: PropertyStandardQuery,
            ..Default::default()
        };
        // Only the descriptor's fixed part is read (the bus type).
        let mut buf = [0u8; 1024];
        let mut returned = 0u32;
        // SAFETY: in and out buffers of the sizes passed.
        let ok = unsafe {
            DeviceIoControl(
                handle,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some(std::ptr::from_ref(&query).cast()),
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some(buf.as_mut_ptr().cast()),
                buf.len() as u32,
                Some(&mut returned),
                None,
            )
            .is_ok()
        };
        if !ok || (returned as usize) < size_of::<STORAGE_DEVICE_DESCRIPTOR>() {
            return false;
        }
        // SAFETY: Windows filled at least a whole descriptor (checked).
        let desc = unsafe {
            buf.as_ptr()
                .cast::<STORAGE_DEVICE_DESCRIPTOR>()
                .read_unaligned()
        };
        desc.BusType == BusTypeUsb
    }

    struct Devices(HDEVINFO);

    impl Drop for Devices {
        fn drop(&mut self) {
            // SAFETY: a list made by `SetupDiGetClassDevsW`.
            unsafe {
                let _ = SetupDiDestroyDeviceInfoList(self.0);
            }
        }
    }

    /// The device of disk `number`, and the disk's own name.
    fn disk_device(number: u32) -> Option<(u32, String)> {
        // SAFETY: a device list owned here; each structure carries its
        // size; the detail buffer is as large as Windows asked for and
        // aligned for the structure at its head.
        unsafe {
            let set = Devices(
                SetupDiGetClassDevsW(
                    Some(&GUID_DEVINTERFACE_DISK),
                    PCWSTR::null(),
                    None,
                    DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
                )
                .ok()?,
            );
            for index in 0..256u32 {
                let mut iface = SP_DEVICE_INTERFACE_DATA {
                    cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
                    ..Default::default()
                };
                if SetupDiEnumDeviceInterfaces(
                    set.0,
                    None,
                    &GUID_DEVINTERFACE_DISK,
                    index,
                    &mut iface,
                )
                .is_err()
                {
                    break;
                }
                let mut required = 0u32;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    set.0,
                    &iface,
                    None,
                    0,
                    Some(&mut required),
                    None,
                );
                if required == 0 {
                    continue;
                }
                let mut storage = vec![0u32; (required as usize).div_ceil(4)];
                let detail = storage
                    .as_mut_ptr()
                    .cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
                (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                let mut info = SP_DEVINFO_DATA {
                    cbSize: size_of::<SP_DEVINFO_DATA>() as u32,
                    ..Default::default()
                };
                if SetupDiGetDeviceInterfaceDetailW(
                    set.0,
                    &iface,
                    Some(detail),
                    required,
                    None,
                    Some(&mut info),
                )
                .is_err()
                {
                    continue;
                }
                let path = PCWSTR(std::ptr::addr_of!((*detail).DevicePath).cast::<u16>());
                let Some(disk) = open(path) else {
                    continue;
                };
                if disk_number(disk.0) != Some(number) {
                    continue;
                }
                let mut name = [0u8; 512];
                let friendly = if SetupDiGetDeviceRegistryPropertyW(
                    set.0,
                    &info,
                    SPDRP_FRIENDLYNAME,
                    None,
                    Some(&mut name),
                    None,
                )
                .is_ok()
                {
                    let units: Vec<u16> = name
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    from_wide(&units)
                } else {
                    String::new()
                };
                return Some((info.DevInst, friendly));
            }
        }
        None
    }

    /// Each listed drive, with the device to eject.
    pub fn scan() -> Vec<(Drive, u32)> {
        let system = std::env::var("SystemDrive")
            .unwrap_or_else(|_| "C:".into())
            .to_ascii_uppercase();
        // SAFETY: no arguments.
        let mask = unsafe { GetLogicalDrives() };
        let mut out = Vec::new();
        for i in 0..26u8 {
            if mask & (1 << i) == 0 {
                continue;
            }
            let letter = char::from(b'A' + i);
            let root = wide(&format!(r"{letter}:\"));
            // SAFETY: a NUL-terminated path.
            let drive_type = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) };
            if drive_type != DRIVE_REMOVABLE && drive_type != DRIVE_FIXED {
                continue;
            }
            let volume_path = wide(&format!(r"\\.\{letter}:"));
            let Some(volume) = open(PCWSTR(volume_path.as_ptr())) else {
                continue;
            };
            let usb = on_usb_bus(volume.0);
            if !is_listed(drive_type, usb, system == format!("{letter}:")) {
                continue;
            }
            let Some(number) = disk_number(volume.0) else {
                continue;
            };
            drop(volume);
            let Some((disk, friendly)) = disk_device(number) else {
                continue;
            };
            let mut parent = 0u32;
            let mut id = [0u16; 512];
            // SAFETY: valid out-pointers; a buffer of the length passed.
            let known = unsafe {
                CM_Get_Parent(&mut parent, disk, 0) == CR_SUCCESS
                    && CM_Get_Device_IDW(parent, &mut id, 0) == CR_SUCCESS
            };
            if !known || !super::is_usb_device(&from_wide(&id)) {
                continue;
            }
            let mut label = [0u16; 261];
            let (mut free, mut total) = (0u64, 0u64);
            // SAFETY: NUL-terminated paths; buffers of the lengths passed.
            let labelled = unsafe {
                let _ = GetDiskFreeSpaceExW(
                    PCWSTR(root.as_ptr()),
                    None,
                    Some(&mut total),
                    Some(&mut free),
                );
                GetVolumeInformationW(
                    PCWSTR(root.as_ptr()),
                    Some(&mut label),
                    None,
                    None,
                    None,
                    None,
                )
                .is_ok()
            };
            let label = if labelled {
                from_wide(&label)
            } else {
                String::new()
            };
            out.push((
                Drive {
                    id: from_wide(&id),
                    letter: format!("{letter}:"),
                    label: if label.trim().is_empty() {
                        friendly
                    } else {
                        label
                    },
                    free,
                    total,
                },
                parent,
            ));
        }
        out
    }

    pub fn eject(id: &str) -> Result<(), Refused> {
        let Some((_, device)) = scan().into_iter().find(|(d, _)| d.id == id) else {
            return Err(Refused::Gone);
        };
        let mut veto = PNP_VETO_TYPE::default();
        let mut veto_name = [0u16; 260];
        // SAFETY: valid out-pointers; a buffer of the length it is.
        let result =
            unsafe { CM_Request_Device_EjectW(device, Some(&mut veto), Some(&mut veto_name), 0) };
        if result == CR_SUCCESS && veto == PNP_VetoTypeUnknown {
            Ok(())
        } else {
            Err(Refused::InUse)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removable_and_usb_disks_are_listed_never_windows_own() {
        assert!(is_listed(DRIVE_REMOVABLE, false, false), "a stick");
        assert!(is_listed(DRIVE_FIXED, true, false), "an external disk");
        assert!(!is_listed(DRIVE_FIXED, false, false), "an inner disk");
        assert!(!is_listed(DRIVE_FIXED, true, true), "Windows on a USB disk");
        assert!(!is_listed(5, true, false), "a disc drive");
    }

    #[test]
    fn only_a_usb_device_is_ever_ejected() {
        assert!(is_usb_device(r"USB\VID_0781&PID_5581\4C530001"));
        assert!(is_usb_device(r"usb\vid_0781"));
        // A disk controller, a card reader on the PCI bus, a hub by its
        // class name, nothing at all.
        for id in [
            r"PCI\VEN_8086&DEV_A352",
            r"SCSI\DISK&VEN_NVME",
            r"USBSTOR\DISK",
            r"ACPI\PNP0A08",
            "",
            "USB",
        ] {
            assert!(!is_usb_device(id), "{id}");
        }
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size(16_000_000_000), "14.9 GB");
        assert_eq!(size(512 * 1024 * 1024), "512 MB");
        assert_eq!(size(2 * 1024 * 1024 * 1024 * 1024), "2.0 TB");
    }

    /// The real drives of this PC: Windows' own is never among them, and a
    /// device that isn't a listed drive is never ejected.
    #[test]
    fn a_real_scan_is_safe() {
        let system = std::env::var("SystemDrive")
            .unwrap_or_default()
            .to_ascii_uppercase();
        for d in list() {
            assert_ne!(d.letter, system);
            assert!(d.id.contains('\\'), "{}", d.id);
        }
        assert_eq!(eject(r"USB\NOT-A-DRIVE"), Err(Refused::Gone));
    }
}
