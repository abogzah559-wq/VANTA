//! The CPU's temperature and power, read by the service
//! ([`crate::processor`] brings them to the app).
//!
//! Windows gives no program the processor's own temperature; it sits in
//! model-specific registers only a driver may read. The PawnIO driver
//! (installed with VANTA when it is chosen) runs small signed modules that
//! read them: Intel's package temperature and energy counter, or AMD
//! Zen's temperature register and energy counter. Everything else on the
//! overlay comes from Windows and NVIDIA's own library.
//!
//! The modules (`pawnio/*.bin`) are PawnIO's own, unchanged
//! (LGPL-2.1, see `build/notices`).
//!
//! `#![allow(unsafe_code)]`: a thin FFI shim over PawnIOLib's documented
//! exports, loaded at run time from PawnIO's own folder.
#![allow(unsafe_code)]

/// One reading: package temperature (°C) and power (W), and whether the
/// processor slows itself for heat now (Intel only: its package thermal
/// status).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuReading {
    pub temp: Option<f64>,
    pub power: Option<f64>,
    pub hot: Option<bool>,
}

/// Which processor family, as `cpuid` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Vendor {
    Intel,
    Amd,
    Other,
}

#[cfg(target_arch = "x86_64")]
pub fn vendor() -> Vendor {
    let r = std::arch::x86_64::__cpuid(0);
    let mut v = Vec::with_capacity(12);
    for reg in [r.ebx, r.edx, r.ecx] {
        v.extend_from_slice(&reg.to_le_bytes());
    }
    match &v[..] {
        b"GenuineIntel" => Vendor::Intel,
        b"AuthenticAMD" => Vendor::Amd,
        _ => Vendor::Other,
    }
}

#[cfg(not(target_arch = "x86_64"))]
pub fn vendor() -> Vendor {
    Vendor::Other
}

/// The package temperature from Intel's thermal status: how far below the
/// throttle point (`tj_max`) it is.
pub fn intel_temp(tj_max: u64, therm_status: u64) -> Option<f64> {
    // Bit 31: the reading is valid.
    if therm_status & (1 << 31) == 0 {
        return None;
    }
    let below = (therm_status >> 16) & 0x7f;
    let t = tj_max.saturating_sub(below) as f64;
    (5.0..=125.0).contains(&t).then_some(t)
}

/// Whether Intel's package thermal status says the processor slows itself
/// for heat now (bit 0: its thermal monitor, PROCHOT, is active).
pub fn intel_hot(therm_status: u64) -> bool {
    therm_status & 1 != 0
}

/// AMD Zen's current temperature register (THM_TCON_CUR_TMP).
pub fn amd_temp(reg: u64) -> Option<f64> {
    let mut t = ((reg >> 21) & 0x7ff) as f64 * 0.125;
    // Bit 19: the "-49 °C" range used by some parts.
    if reg & (1 << 19) != 0 {
        t -= 49.0;
    }
    (5.0..=125.0).contains(&t).then_some(t)
}

/// Joules per count from a RAPL power-unit register (bits 12:8).
pub fn energy_unit(unit_reg: u64) -> f64 {
    let esu = (unit_reg >> 8) & 0x1f;
    1.0 / (1u64 << esu) as f64
}

/// Watts between two reads of a 32-bit energy counter (which wraps).
pub fn watts(before: u64, after: u64, unit: f64, seconds: f64) -> Option<f64> {
    if seconds <= 0.05 {
        return None;
    }
    let delta = (after as u32).wrapping_sub(before as u32) as f64;
    let w = delta * unit / seconds;
    (0.0..1000.0).contains(&w).then_some(w)
}

#[cfg(windows)]
mod win {
    use super::{CpuReading, Vendor};
    use std::time::Instant;
    use windows::core::{HRESULT, PCSTR, PCWSTR};
    use windows::Win32::Foundation::{FreeLibrary, HANDLE, HMODULE};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH,
    };

    type Open = unsafe extern "system" fn(*mut HANDLE) -> HRESULT;
    type Load = unsafe extern "system" fn(HANDLE, *const u8, usize) -> HRESULT;
    type Execute = unsafe extern "system" fn(
        HANDLE,
        PCSTR,
        *const u64,
        usize,
        *mut u64,
        usize,
        *mut usize,
    ) -> HRESULT;
    type Close = unsafe extern "system" fn(HANDLE) -> HRESULT;

    const INTEL_MODULE: &[u8] = include_bytes!("../pawnio/IntelMSR.bin");
    const AMD_MODULE: &[u8] = include_bytes!("../pawnio/AMDFamily17.bin");

    const IA32_PACKAGE_THERM_STATUS: u64 = 0x1B1;
    const MSR_TEMPERATURE_TARGET: u64 = 0x1A2;
    const MSR_RAPL_POWER_UNIT: u64 = 0x606;
    const MSR_PKG_ENERGY_STATUS: u64 = 0x611;
    const AMD_RAPL_POWER_UNIT: u64 = 0xC001_0299;
    const AMD_PKG_ENERGY: u64 = 0xC001_029B;
    const AMD_THM_TCON_CUR_TMP: u64 = 0x0005_9800;

    /// An open PawnIO handle with the right module loaded.
    pub struct CpuSensors {
        module: HMODULE,
        handle: HANDLE,
        execute: Execute,
        close: Close,
        vendor: Vendor,
        tj_max: u64,
        unit: Option<f64>,
        last: Option<(u64, Instant)>,
    }

    // SAFETY: the handle and the library are used from one thread at a time
    // (the poller owns the reader).
    unsafe impl Send for CpuSensors {}

    fn sym<F>(module: HMODULE, name: &std::ffi::CStr) -> Option<F> {
        // SAFETY: a loaded module and a NUL-terminated name.
        let p = unsafe { GetProcAddress(module, PCSTR(name.as_ptr().cast())) }?;
        // SAFETY: the caller names the documented signature; both are
        // pointer-sized.
        Some(unsafe { std::mem::transmute_copy::<_, F>(&p) })
    }

    impl CpuSensors {
        /// Opens PawnIO and loads the module for this processor. `None`
        /// without the driver, without admin rights, or on a processor
        /// without a module.
        pub fn open() -> Option<Self> {
            let vendor = super::vendor();
            let blob = match vendor {
                Vendor::Intel => INTEL_MODULE,
                Vendor::Amd => AMD_MODULE,
                Vendor::Other => return None,
            };
            let dir = std::env::var_os("ProgramFiles")?;
            let path = std::path::Path::new(&dir).join(r"PawnIO\PawnIOLib.dll");
            if !path.exists() {
                return None;
            }
            let wide: Vec<u16> = path
                .as_os_str()
                .to_string_lossy()
                .encode_utf16()
                .chain(Some(0))
                .collect();
            // SAFETY: a full path to PawnIO's own library.
            let module = unsafe {
                LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH)
            }
            .ok()?;
            let opened = (|| {
                let open: Open = sym(module, c"pawnio_open")?;
                let load: Load = sym(module, c"pawnio_load")?;
                let execute: Execute = sym(module, c"pawnio_execute")?;
                let close: Close = sym(module, c"pawnio_close")?;
                let mut handle = HANDLE::default();
                // SAFETY: documented signatures; the blob lives for the call.
                unsafe {
                    if open(&mut handle).is_err() {
                        return None;
                    }
                    if load(handle, blob.as_ptr(), blob.len()).is_err() {
                        let _ = close(handle);
                        return None;
                    }
                }
                Some((handle, execute, close))
            })();
            let Some((handle, execute, close)) = opened else {
                // SAFETY: loaded above, not used after.
                let _ = unsafe { FreeLibrary(module) };
                return None;
            };
            let mut s = Self {
                module,
                handle,
                execute,
                close,
                vendor,
                tj_max: 100,
                unit: None,
                last: None,
            };
            match vendor {
                Vendor::Intel => {
                    if let Some(t) = s.call("ioctl_read_msr", MSR_TEMPERATURE_TARGET) {
                        let tj = (t >> 16) & 0xff;
                        if (60..=125).contains(&tj) {
                            s.tj_max = tj;
                        }
                    }
                    s.unit = s
                        .call("ioctl_read_msr", MSR_RAPL_POWER_UNIT)
                        .map(super::energy_unit);
                }
                Vendor::Amd => {
                    s.unit = s
                        .call("ioctl_read_msr", AMD_RAPL_POWER_UNIT)
                        .map(super::energy_unit);
                }
                Vendor::Other => {}
            }
            Some(s)
        }

        fn call(&self, name: &str, arg: u64) -> Option<u64> {
            let name = std::ffi::CString::new(name).ok()?;
            let input = [arg];
            let mut out = [0u64; 1];
            let mut got = 0usize;
            // SAFETY: an open handle; in/out buffers sized as passed (in
            // 64-bit words, as PawnIO counts them).
            let r = unsafe {
                (self.execute)(
                    self.handle,
                    PCSTR(name.as_ptr().cast()),
                    input.as_ptr(),
                    input.len(),
                    out.as_mut_ptr(),
                    out.len(),
                    &mut got,
                )
            };
            (r.is_ok() && got >= 1).then_some(out[0])
        }

        pub fn read(&mut self) -> CpuReading {
            let (temp, hot) = match self.vendor {
                Vendor::Intel => {
                    let status = self.call("ioctl_read_msr", IA32_PACKAGE_THERM_STATUS);
                    (
                        status.and_then(|v| super::intel_temp(self.tj_max, v)),
                        status.map(super::intel_hot),
                    )
                }
                Vendor::Amd => (
                    self.call("ioctl_read_smn", AMD_THM_TCON_CUR_TMP)
                        .and_then(super::amd_temp),
                    None,
                ),
                Vendor::Other => (None, None),
            };
            let energy_msr = match self.vendor {
                Vendor::Intel => Some(MSR_PKG_ENERGY_STATUS),
                Vendor::Amd => Some(AMD_PKG_ENERGY),
                Vendor::Other => None,
            };
            let mut power = None;
            if let (Some(msr), Some(unit)) = (energy_msr, self.unit) {
                if let Some(now) = self.call("ioctl_read_msr", msr) {
                    let at = Instant::now();
                    if let Some((before, then)) = self.last {
                        power = super::watts(before, now, unit, (at - then).as_secs_f64());
                    }
                    self.last = Some((now, at));
                }
            }
            CpuReading { temp, power, hot }
        }
    }

    impl Drop for CpuSensors {
        fn drop(&mut self) {
            // SAFETY: opened in `open`, closed once here; the library after.
            unsafe {
                // pawnio_close closes the handle itself.
                let _ = (self.close)(self.handle);
                let _ = FreeLibrary(self.module);
            }
        }
    }
}

#[cfg(windows)]
pub use win::CpuSensors;

#[cfg(not(windows))]
pub struct CpuSensors;

#[cfg(not(windows))]
impl CpuSensors {
    pub fn open() -> Option<Self> {
        None
    }
    pub fn read(&mut self) -> CpuReading {
        CpuReading::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intel_reads_below_the_throttle_point() {
        // Valid, 38 °C below a 100 °C throttle point.
        let status = (1u64 << 31) | (38 << 16);
        assert_eq!(intel_temp(100, status), Some(62.0));
        assert_eq!(intel_temp(100, 38 << 16), None, "not valid");
    }

    #[test]
    fn intel_says_when_it_slows_itself_for_heat() {
        let cool = (1u64 << 31) | (38 << 16);
        assert!(!intel_hot(cool));
        // Bit 0: the thermal monitor is active now; bit 1 (it was, since
        // last cleared) is not now.
        assert!(intel_hot(cool | 1));
        assert!(!intel_hot(cool | 2));
    }

    #[test]
    fn amd_reads_eighths_of_a_degree() {
        let reg = (8 * 55u64) << 21;
        assert_eq!(amd_temp(reg), Some(55.0));
        assert_eq!(amd_temp(reg | (1 << 19)), Some(6.0));
    }

    #[test]
    fn power_from_a_wrapping_counter() {
        let unit = energy_unit(14 << 8); // 1/16384 J
        let w = watts(u32::MAX as u64 - 8191, 8192, unit, 1.0).unwrap();
        assert!((w - 1.0).abs() < 0.01, "{w}");
        assert_eq!(watts(0, 10, unit, 0.0), None);
    }
}
