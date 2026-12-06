//! The readings VANTA shows for the processor and the graphics card, as one
//! record filled each tick from Windows and NVIDIA (`cpu_sensors`, `nvml`),
//! and how graphics cards' names are compared.

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct Readings {
    /// Device name of the GPU currently selected for display.
    pub gpu_name: Option<String>,
    pub gpu_load: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub gpu_freq: Option<f64>,
    pub gpu_mem_freq: Option<f64>,
    pub gpu_power: Option<f64>,
    pub gpu_fan: Option<f64>,
    pub vram_used: Option<f64>,
    pub vram_total: Option<f64>,
    pub cpu_temp: Option<f64>,
    pub cpu_power: Option<f64>,
    /// All detected GPU devices: `(device_name, vram_total_mb)`, for the
    /// tray's choice of card.
    pub gpu_devices: Vec<(String, f64)>,
}

/// Canonical form of a GPU adapter name for comparisons: lower-case, `(TM)`,
/// `(R)`, `™` and `®` removed, whitespace collapsed. Two sources don't always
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
    pub fn of(data: &Readings) -> Self {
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
    fn gpu_names_match_across_spellings() {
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
