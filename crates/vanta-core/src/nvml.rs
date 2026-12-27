//! NVIDIA GPU readings straight from the driver's NVML library, with no
//! service and no admin rights: load, temperature, clocks, power, fan,
//! VRAM and whether heat holds it back. The sensor service gives the same
//! numbers (and more); this fills them in from the first second after
//! launch, and whenever the service is not installed or not running.
//!
//! `nvml.dll` ships with every NVIDIA driver; it is loaded at run time, so
//! machines without one simply get `None`.
//!
//! `#![allow(unsafe_code)]`: a thin FFI shim; every call goes through the
//! functions NVML exports, with the documented signatures.
#![allow(unsafe_code)]

/// One read of the first NVIDIA GPU.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NvmlReading {
    pub name: Option<String>,
    /// Graphics engine use, percent.
    pub load: Option<f64>,
    /// Core temperature, °C.
    pub temp: Option<f64>,
    /// Graphics clock, MHz.
    pub freq: Option<f64>,
    /// Memory clock, MHz.
    pub mem_freq: Option<f64>,
    /// Board power, W.
    pub power: Option<f64>,
    /// Fan speed, percent of maximum.
    pub fan: Option<f64>,
    pub vram_used_mb: Option<f64>,
    pub vram_total_mb: Option<f64>,
    /// Whether heat holds the card's clocks back now (the driver's own
    /// reasons: its software or hardware thermal slowdown).
    pub hot: Option<bool>,
}

/// What a read asks the card for. Each is a call into the driver, and on a
/// laptop's graphics card each costs about 0.7 ms of the processor: a
/// reading taken every second asks only for what it shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wanted {
    pub load: bool,
    pub temp: bool,
    /// The graphics and the memory clock.
    pub clocks: bool,
    pub power: bool,
    pub fan: bool,
    /// VRAM used and in all.
    pub memory: bool,
    /// Why the clocks are held back: heat among the reasons.
    pub slowdown: bool,
}

impl Wanted {
    pub const ALL: Wanted = Wanted {
        load: true,
        temp: true,
        clocks: true,
        power: true,
        fan: true,
        memory: true,
        slowdown: true,
    };

    pub fn any(self) -> bool {
        self != Wanted::default()
    }
}

/// `nvmlClocksThrottleReasonSwThermalSlowdown` and `...HwThermalSlowdown`:
/// the reasons that are heat.
const HEAT: u64 = 0x20 | 0x40;

/// Whether the driver's reasons for holding the clocks back include heat.
pub fn heat_slows(reasons: u64) -> bool {
    reasons & HEAT != 0
}

/// Milliwatts to watts; NVML reports power in mW.
fn watts(milliwatts: u32) -> f64 {
    f64::from(milliwatts) / 1000.0
}

/// Bytes to MiB, the unit the rest of the app uses for VRAM.
fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

#[cfg(windows)]
pub use imp::Nvml;

#[cfg(not(windows))]
pub struct Nvml;

#[cfg(not(windows))]
impl Nvml {
    pub fn load() -> Option<Self> {
        None
    }
    pub fn read(&self) -> Option<NvmlReading> {
        None
    }
    pub fn read_only(&self, _: Wanted) -> Option<NvmlReading> {
        None
    }
}

#[cfg(windows)]
mod imp {
    use super::{heat_slows, mib, watts, NvmlReading, Wanted};
    use std::ffi::{c_char, c_void, CStr};
    use windows::core::{w, PCSTR};
    use windows::Win32::Foundation::{FreeLibrary, HMODULE};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    type Device = *mut c_void;
    type Ret = i32;
    const SUCCESS: Ret = 0;

    #[repr(C)]
    #[derive(Default)]
    struct Utilization {
        gpu: u32,
        memory: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Memory {
        total: u64,
        free: u64,
        used: u64,
    }

    struct Api {
        shutdown: unsafe extern "C" fn() -> Ret,
        handle_by_index: unsafe extern "C" fn(u32, *mut Device) -> Ret,
        name: unsafe extern "C" fn(Device, *mut c_char, u32) -> Ret,
        utilization: unsafe extern "C" fn(Device, *mut Utilization) -> Ret,
        temperature: unsafe extern "C" fn(Device, u32, *mut u32) -> Ret,
        clock: unsafe extern "C" fn(Device, u32, *mut u32) -> Ret,
        power: unsafe extern "C" fn(Device, *mut u32) -> Ret,
        fan: unsafe extern "C" fn(Device, *mut u32) -> Ret,
        memory: unsafe extern "C" fn(Device, *mut Memory) -> Ret,
        /// Not in every driver: none when it is missing.
        reasons: Option<unsafe extern "C" fn(Device, *mut u64) -> Ret>,
    }

    /// A loaded and initialised NVML. Dropping it shuts NVML down and
    /// unloads the library.
    pub struct Nvml {
        module: HMODULE,
        api: Api,
        device: Device,
        name: Option<String>,
    }

    // SAFETY: NVML is documented as thread-safe; the handles are plain
    // pointers owned by the library, valid until shutdown in Drop.
    unsafe impl Send for Nvml {}

    /// Looks up `symbol` in `module` as a function pointer of type `F`.
    ///
    /// # Safety
    /// `F` must be the function type NVML documents for `symbol`.
    unsafe fn sym<F: Copy>(module: HMODULE, symbol: &CStr) -> Option<F> {
        // SAFETY: `symbol` is NUL-terminated; `module` is a live module.
        let p = unsafe { GetProcAddress(module, PCSTR(symbol.as_ptr().cast())) }?;
        // SAFETY: the caller names the documented signature; a function
        // pointer and `F` are both pointer-sized.
        Some(unsafe { std::mem::transmute_copy::<_, F>(&p) })
    }

    impl Nvml {
        /// Loads NVML from System32 and opens the first GPU. `None` when
        /// the machine has no NVIDIA driver or no NVIDIA GPU.
        pub fn load() -> Option<Self> {
            // SAFETY: a constant path; only System32 is searched, so no
            // DLL planted next to the app can be picked up.
            let module =
                unsafe { LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
                    .ok()?;
            match Self::open(module) {
                Some(nvml) => Some(nvml),
                None => {
                    // SAFETY: loaded above and not used after this.
                    let _ = unsafe { FreeLibrary(module) };
                    None
                }
            }
        }

        fn open(module: HMODULE) -> Option<Self> {
            // SAFETY: each type below is NVML's documented signature.
            let api = unsafe {
                let init: unsafe extern "C" fn() -> Ret = sym(module, c"nvmlInit_v2")?;
                if init() != SUCCESS {
                    return None;
                }
                Api {
                    shutdown: sym(module, c"nvmlShutdown")?,
                    handle_by_index: sym(module, c"nvmlDeviceGetHandleByIndex_v2")?,
                    name: sym(module, c"nvmlDeviceGetName")?,
                    utilization: sym(module, c"nvmlDeviceGetUtilizationRates")?,
                    temperature: sym(module, c"nvmlDeviceGetTemperature")?,
                    clock: sym(module, c"nvmlDeviceGetClockInfo")?,
                    power: sym(module, c"nvmlDeviceGetPowerUsage")?,
                    fan: sym(module, c"nvmlDeviceGetFanSpeed")?,
                    memory: sym(module, c"nvmlDeviceGetMemoryInfo")?,
                    reasons: sym(module, c"nvmlDeviceGetCurrentClocksThrottleReasons"),
                }
            };
            let mut device: Device = std::ptr::null_mut();
            // SAFETY: NVML is initialised; `device` is a valid out pointer.
            if unsafe { (api.handle_by_index)(0, &mut device) } != SUCCESS {
                // SAFETY: initialised above.
                unsafe { (api.shutdown)() };
                return None;
            }
            let mut buf = [0 as c_char; 96];
            // SAFETY: the buffer length passed is the buffer's length.
            let name = (unsafe { (api.name)(device, buf.as_mut_ptr(), buf.len() as u32) }
                == SUCCESS)
                .then(|| {
                    // SAFETY: NVML NUL-terminates within the given length.
                    unsafe { CStr::from_ptr(buf.as_ptr()) }
                        .to_string_lossy()
                        .trim()
                        .to_string()
                })
                .filter(|n| !n.is_empty());
            Some(Self {
                module,
                api,
                device,
                name,
            })
        }

        /// The readings `wanted` asks for, the others `None`; none when
        /// none of them comes.
        pub fn read_only(&self, wanted: Wanted) -> Option<NvmlReading> {
            let d = self.device;
            let a = &self.api;
            let mut util = Utilization::default();
            let mut temp = 0u32;
            let mut gfx = 0u32;
            let mut mem_clk = 0u32;
            let mut mw = 0u32;
            let mut fan = 0u32;
            let mut mem = Memory::default();
            // SAFETY: `d` is the handle NVML gave; every pointer is a
            // valid out parameter on this stack frame.
            let (u, t, g, m, p, f, v) = unsafe {
                (
                    wanted.load && (a.utilization)(d, &mut util) == SUCCESS,
                    wanted.temp && (a.temperature)(d, 0, &mut temp) == SUCCESS,
                    wanted.clocks && (a.clock)(d, 0, &mut gfx) == SUCCESS,
                    wanted.clocks && (a.clock)(d, 2, &mut mem_clk) == SUCCESS,
                    wanted.power && (a.power)(d, &mut mw) == SUCCESS,
                    wanted.fan && (a.fan)(d, &mut fan) == SUCCESS,
                    wanted.memory && (a.memory)(d, &mut mem) == SUCCESS,
                )
            };
            let mut reasons = 0u64;
            let r = wanted.slowdown
                && a.reasons.is_some_and(|reasons_of| {
                    // SAFETY: as above; the function is the driver's own.
                    unsafe { reasons_of(d, &mut reasons) == SUCCESS }
                });
            if !(u || t || g || m || p || f || v || r) {
                return None;
            }
            Some(NvmlReading {
                name: self.name.clone(),
                load: u.then_some(f64::from(util.gpu)),
                temp: t.then_some(f64::from(temp)),
                freq: g.then_some(f64::from(gfx)),
                mem_freq: m.then_some(f64::from(mem_clk)),
                power: p.then_some(watts(mw)),
                fan: f.then_some(f64::from(fan)),
                vram_used_mb: v.then_some(mib(mem.used)),
                vram_total_mb: (v && mem.total > 0).then_some(mib(mem.total)),
                hot: r.then(|| heat_slows(reasons)),
            })
        }
    }

    impl Drop for Nvml {
        fn drop(&mut self) {
            // SAFETY: initialised in `open`; the module outlives the call.
            unsafe {
                (self.api.shutdown)();
                let _ = FreeLibrary(self.module);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert_eq!(watts(185_250), 185.25);
        assert_eq!(mib(12 * 1024 * 1024 * 1024), 12_288.0);
    }

    #[test]
    fn heat_is_two_of_the_drivers_reasons() {
        assert!(!heat_slows(0));
        // Idle, the application's clocks, power: not heat.
        assert!(!heat_slows(0x1 | 0x2 | 0x4 | 0x80));
        assert!(heat_slows(0x20), "software thermal slowdown");
        assert!(heat_slows(0x40 | 0x4), "hardware thermal slowdown");
    }

    #[test]
    fn loading_never_panics() {
        // On a machine with an NVIDIA GPU this reads; elsewhere it's None.
        if let Some(nvml) = Nvml::load() {
            // Only what is asked for comes.
            if let Some(r) = nvml.read_only(Wanted {
                temp: true,
                ..Wanted::default()
            }) {
                assert!(r.temp.is_some());
                assert!(r.load.is_none() && r.power.is_none() && r.vram_used_mb.is_none());
            }
            assert_eq!(nvml.read_only(Wanted::default()), None);
        }
    }
}
