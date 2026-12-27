//! Whether the PC has a battery.
#![allow(unsafe_code)] // One FFI call filling a stack struct.

/// Whether Windows reports a system battery (`GetSystemPowerStatus`: one
/// call, microseconds, no COM or WMI). An unknown state counts as none.
#[cfg(windows)]
pub fn system_battery_present() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: the out-pointer is a local struct, valid for the call.
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return false;
    }
    battery_flag_means_battery(status.BatteryFlag)
}

#[cfg(not(windows))]
pub fn system_battery_present() -> bool {
    false
}

/// `SYSTEM_POWER_STATUS.BatteryFlag`: 128 = no system battery, 255 = unknown.
#[cfg(any(windows, test))]
fn battery_flag_means_battery(flag: u8) -> bool {
    flag != 128 && flag != 255
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Moved from `gpu_guard.rs` with the presence check (#473).
    #[test]
    fn battery_flag_maps_to_presence() {
        assert!(!battery_flag_means_battery(128), "no system battery");
        assert!(!battery_flag_means_battery(255), "unknown status");
        assert!(battery_flag_means_battery(1), "high");
        assert!(battery_flag_means_battery(8), "charging");
        assert!(battery_flag_means_battery(0), "between low and high");
    }
}
