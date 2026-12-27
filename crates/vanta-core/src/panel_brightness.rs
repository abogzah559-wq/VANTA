//! Windows' brightness of a built-in screen (a laptop's panel), which
//! answers no DDC/CI: WMI's `root\WMI` `WmiMonitorBrightness` (its level,
//! 0 to 100) and `WmiMonitorBrightnessMethods.WmiSetBrightness`, what the
//! brightness slider in Windows' quick settings moves.

/// Each built-in screen's WMI instance name and brightness, 0 to 100;
/// none on a PC without one.
pub fn levels() -> Vec<(String, u8)> {
    #[cfg(windows)]
    {
        win::levels().unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Sets the built-in screen `instance` to `level` (0 to 100) now; false
/// when Windows refused or there is no such screen.
pub fn set(instance: &str, level: u8) -> bool {
    #[cfg(windows)]
    {
        win::set(instance, level.min(100)).is_some()
    }
    #[cfg(not(windows))]
    {
        let _ = (instance, level);
        false
    }
}

/// Whether a WMI instance name (`DISPLAY\BOE0812\4&…_0`) and a monitor's
/// device ID (`MONITOR\BOE0812\{…}\0001`) are the same screen: the same
/// model, the second part of each.
pub fn same_screen(instance: &str, monitor_id: &str) -> bool {
    let model = |s: &str| s.split('\\').nth(1).map(str::to_ascii_uppercase);
    matches!((model(instance), model(monitor_id)), (Some(a), Some(b)) if !a.is_empty() && a == b)
}

#[cfg(windows)]
mod win {
    use serde::{Deserialize, Serialize};
    use wmi::WMIConnection;

    #[derive(Deserialize)]
    #[serde(rename = "WmiMonitorBrightness")]
    struct Level {
        #[serde(rename = "InstanceName")]
        instance: String,
        #[serde(rename = "CurrentBrightness")]
        current: u8,
        #[serde(rename = "Active")]
        active: bool,
    }

    #[derive(Deserialize)]
    #[serde(rename = "WmiMonitorBrightnessMethods")]
    struct Methods {
        #[serde(rename = "__Path")]
        path: String,
        #[serde(rename = "InstanceName")]
        instance: String,
    }

    #[derive(Serialize)]
    struct SetIn {
        #[serde(rename = "Timeout")]
        timeout: u32,
        #[serde(rename = "Brightness")]
        brightness: u8,
    }

    fn connect() -> Option<WMIConnection> {
        WMIConnection::with_namespace_path("ROOT\\WMI").ok()
    }

    pub fn levels() -> Option<Vec<(String, u8)>> {
        let rows: Vec<Level> = connect()?
            .raw_query("SELECT InstanceName, CurrentBrightness, Active FROM WmiMonitorBrightness")
            .ok()?;
        Some(
            rows.into_iter()
                .filter(|r| r.active)
                .map(|r| (r.instance, r.current.min(100)))
                .collect(),
        )
    }

    pub fn set(instance: &str, level: u8) -> Option<()> {
        let conn = connect()?;
        let rows: Vec<Methods> = conn
            .raw_query("SELECT * FROM WmiMonitorBrightnessMethods")
            .ok()?;
        let row = rows
            .into_iter()
            .find(|r| r.instance.eq_ignore_ascii_case(instance))?;
        conn.exec_instance_method::<Methods, ()>(
            &row.path,
            "WmiSetBrightness",
            SetIn {
                timeout: 0,
                brightness: level,
            },
        )
        .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panel_is_matched_to_its_monitor_by_model() {
        assert!(same_screen(
            r"DISPLAY\BOE0812\4&2a5f3c1&0&UID8388688_0",
            r"MONITOR\boe0812\{4d36e96e-e325-11ce-bfc1-08002be10318}\0001"
        ));
        assert!(!same_screen(
            r"DISPLAY\BOE0812\4&2a5f3c1&0&UID8388688_0",
            r"MONITOR\DEL4321\{4d36e96e-e325-11ce-bfc1-08002be10318}\0002"
        ));
        assert!(!same_screen("", ""));
    }

    /// Reads this PC's built-in screens (none on a desktop); changes
    /// nothing.
    #[test]
    #[ignore = "reads this PC's screens"]
    fn the_built_in_screens_are_read() {
        let found = levels();
        println!("{found:?}");
        assert!(found.iter().all(|(_, level)| *level <= 100));
    }
}
