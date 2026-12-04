//! The readings VANTA shows for the processor and the graphics card, as one
//! record filled each tick from Windows and NVIDIA (`cpu_sensors`, `nvml`),
//! and how graphics cards' names are compared.

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct LhmData {
    /// Device name of the GPU currently selected for display (grandparent in LHM tree).
    pub gpu_name: Option<String>,
    pub gpu_load: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_hotspot: Option<f64>,
    /// VRAM temperature: NVIDIA's memory junction, AMD's "GPU Memory".
    pub gpu_mem_temp: Option<f64>,
    pub gpu_freq: Option<f64>,
    pub gpu_mem_freq: Option<f64>,
    pub gpu_power: Option<f64>,
    /// Sum of power across all detected GPU devices. Use this for system-wide
    /// power estimates; `gpu_power` is the selected GPU only.
    pub total_gpu_power: Option<f64>,
    pub gpu_fan: Option<f64>,
    pub vram_used: Option<f64>,
    pub vram_total: Option<f64>,
    pub gpu_d3d_3d: Option<f64>,
    pub gpu_d3d_vdec: Option<f64>,
    pub cpu_temp: Option<f64>,
    pub cpu_power: Option<f64>,
    pub ram_temp: Option<f64>,
    /// Active motherboard fan channels: `(label, rpm)`, sorted descending by RPM, capped at 5.
    /// Channels reporting 0 RPM are excluded (LHM sentinel for disconnected/inactive headers).
    /// Extracted from `/lpc/` sensors so any Super I/O chip variant is covered without naming it.
    pub mb_fans: Vec<(String, f64)>,
    /// Motherboard temperature sensors from the Super I/O chip.
    /// Values < 5 °C are filtered out — LHM uses near-zero as a sentinel for unconfigured slots.
    pub mb_temps: Vec<(String, f64)>,
    /// Named voltage rails from the Super I/O chip.
    /// Generic "Voltage #N" slots (unmapped hardware pins) are excluded.
    pub mb_voltages: Vec<(String, f64)>,
    /// Super I/O chip name (e.g. "Nuvoton NCT6799D"), taken from the grandparent of the first
    /// `/lpc/` sensor. `None` when no LPC sensors are present (laptops, LHM not running).
    pub mb_chip: Option<String>,
    pub disk_read: f64,
    pub disk_write: f64,
    pub net_up: f64,
    pub net_down: f64,
    /// Per-device disk temperatures: `(device_name, temp_celsius)`, in LHM device order.
    pub disk_temps: Vec<(String, f64)>,
    /// All detected GPU devices: `(device_name, vram_total_mb)`.
    /// Used by the frontend to display GPU selector; the backend selects which GPU data to return
    /// in `gpu_*` fields based on user preference and load heuristics.
    pub gpu_devices: Vec<(String, f64)>,
    /// The GPU picked in Settings (`preferred_gpu`) when the sensor service
    /// sends other GPUs but not that one — the `gpu_*` fields then show
    /// another adapter, and the GPU panel says so (#528).
    pub gpu_missing: Option<String>,
}

/// Canonical form of a GPU adapter name for comparisons: lower-case, `(TM)`,
/// `(R)`, `™` and `®` removed, whitespace collapsed. WMI and LHM don't always
/// agree on these marks (e.g. "AMD Radeon(TM) 890M" vs "AMD Radeon 890M").
pub fn normalize_gpu_name(name: &str) -> String {
    let lower = name.to_lowercase();
    let stripped = lower
        .replace("(tm)", " ")
        .replace("(r)", " ")
        .replace(['™', '®'], " ");
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether two GPU adapter names refer to the same device — normalized
/// equality, or one containing the other (a user preference saved from one
/// source must still match the other's slightly different name).
pub fn gpu_names_match(a: &str, b: &str) -> bool {
    let (a, b) = (normalize_gpu_name(a), normalize_gpu_name(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a == b || a.contains(&b) || b.contains(&a)
}

/// What the GPU panel shows from a sample: the card, and whether its
/// temperature and power are there. A change goes into the debug log (#559),
/// so a reading that disappears has a time to match against sleep, a game or
/// a driver reset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuShown {
    pub name: Option<String>,
    pub temp: bool,
    pub power: bool,
}

impl GpuShown {
    pub fn of(data: &LhmData) -> Self {
        Self {
            name: data.gpu_name.clone(),
            temp: data.gpu_temp.is_some(),
            power: data.gpu_power.is_some(),
        }
    }

    fn describe(&self) -> String {
        let said = |there: bool| if there { "reported" } else { "missing" };
        format!(
            "{} — temperature {}, power {}",
            self.name.as_deref().unwrap_or("no graphics card"),
            said(self.temp),
            said(self.power)
        )
    }
}

/// The debug-log line for `now` after `before`; `None` when nothing changed.
pub fn gpu_shown_change(before: Option<&GpuShown>, now: &GpuShown) -> Option<String> {
    match before {
        Some(before) if before == now => None,
        Some(before) => Some(format!(
            "gpu: showing {} (was {})",
            now.describe(),
            before.describe()
        )),
        None => Some(format!("gpu: showing {}", now.describe())),
    }
}

#[cfg(test)]
mod tests {
    use super::{gpu_names_match, gpu_shown_change, normalize_gpu_name, GpuShown};

    #[test]
    fn normalize_gpu_name_strips_marks_case_and_spacing() {
        assert_eq!(
            normalize_gpu_name("  AMD Radeon(TM)  890M Graphics "),
            "amd radeon 890m graphics"
        );
        assert_eq!(
            normalize_gpu_name("Intel(R) Arc(TM) A770 Graphics"),
            "intel arc a770 graphics"
        );
        assert_eq!(normalize_gpu_name("Intel® Arc™ A770"), "intel arc a770");
    }

    #[test]
    fn gpu_names_match_across_wmi_and_lhm_spellings() {
        assert!(gpu_names_match(
            "AMD Radeon(TM) 890M Graphics",
            "AMD Radeon 890M Graphics"
        ));
        assert!(gpu_names_match(
            "NVIDIA GeForce RTX 5070 Ti Laptop GPU",
            "nvidia geforce rtx 5070 ti laptop gpu"
        ));
        assert!(!gpu_names_match(
            "AMD Radeon(TM) 890M Graphics",
            "NVIDIA GeForce RTX 5070 Ti Laptop GPU"
        ));
        assert!(!gpu_names_match("", "AMD Radeon 890M"));
    }

    #[test]
    fn a_gpu_reading_that_disappears_is_logged_once() {
        let shown = |temp, power| GpuShown {
            name: Some("NVIDIA GeForce RTX 5070 Ti".into()),
            temp,
            power,
        };
        assert_eq!(
            gpu_shown_change(None, &shown(true, true)).as_deref(),
            Some("gpu: showing NVIDIA GeForce RTX 5070 Ti — temperature reported, power reported")
        );
        assert_eq!(
            gpu_shown_change(Some(&shown(true, true)), &shown(true, true)),
            None
        );
        assert_eq!(
            gpu_shown_change(Some(&shown(true, true)), &shown(false, false)).as_deref(),
            Some(
                "gpu: showing NVIDIA GeForce RTX 5070 Ti — temperature missing, power missing \
                 (was NVIDIA GeForce RTX 5070 Ti — temperature reported, power reported)"
            )
        );
        let other = GpuShown {
            name: Some("AMD Radeon(TM) Graphics".into()),
            temp: true,
            power: true,
        };
        assert!(gpu_shown_change(Some(&shown(true, true)), &other)
            .unwrap()
            .starts_with("gpu: showing AMD Radeon(TM) Graphics — "));
    }
}
