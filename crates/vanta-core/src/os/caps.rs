//! The capability table (`01` §8): for each feature that not every
//! supported Windows has, `available` or `hidden` here. Hidden means
//! absent from the UI, not disabled. Windows 11 is build 22000 and up;
//! Windows 10 22H2 is 19045.
//!
//! The table is [`Feature::ALL`]: an item that brings such a feature adds
//! it, with the rule that decides it. "Export report" (`03` F4.3) writes
//! the whole table with the Windows it was read on.

use serde::Serialize;

/// The first build of Windows 11.
pub const ELEVEN: u32 = 22000;

/// Whether a feature shows on this Windows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Availability {
    Available,
    Hidden,
}

/// The Windows VANTA runs on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Windows {
    /// Its build, 26100 for Windows 11 24H2.
    pub build: u32,
    /// Its update revision (the number after the build's dot).
    pub revision: u32,
    /// Its version as Windows names it, `24H2`; empty when unknown.
    pub version: String,
    /// Its edition as Windows names it (`EditionID`): `Core` (Home),
    /// `Professional`, `Enterprise`, `Education`…; empty when unknown.
    pub edition: String,
}

impl Windows {
    /// This PC's, read once.
    pub fn this() -> &'static Windows {
        static THIS: std::sync::OnceLock<Windows> = std::sync::OnceLock::new();
        THIS.get_or_init(read)
    }

    pub fn is_11(&self) -> bool {
        self.build >= ELEVEN
    }

    /// Whether it is an edition that reads the policies Microsoft keeps
    /// for Enterprise and Education.
    pub fn is_enterprise(&self) -> bool {
        self.edition.contains("Enterprise") || self.edition.starts_with("Education")
    }
}

/// A feature that not every supported Windows has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Feature {
    /// The tweaks for what only Windows 10 has (`07` P2).
    Windows10Tweaks,
    /// The tweaks for what only Windows 11 has.
    Windows11Tweaks,
    /// The tweaks made of policies that only Enterprise and Education
    /// read.
    EnterpriseTweaks,
}

impl Feature {
    /// Every feature of the table, in order.
    pub const ALL: [Feature; 3] = [
        Feature::Windows10Tweaks,
        Feature::Windows11Tweaks,
        Feature::EnterpriseTweaks,
    ];

    /// Whether it shows on `windows`.
    pub fn on(self, windows: &Windows) -> Availability {
        let shows = match self {
            Feature::Windows10Tweaks => !windows.is_11(),
            Feature::Windows11Tweaks => windows.is_11(),
            Feature::EnterpriseTweaks => windows.is_enterprise(),
        };
        if shows {
            Availability::Available
        } else {
            Availability::Hidden
        }
    }
}

/// The table for `windows`, as the report writes it.
#[derive(Clone, Debug, Serialize)]
pub struct Table {
    pub windows: Windows,
    /// Each feature by its name.
    pub features: std::collections::BTreeMap<String, Availability>,
}

/// The table for `windows`.
pub fn table(windows: &Windows) -> Table {
    Table {
        windows: windows.clone(),
        features: Feature::ALL
            .iter()
            .map(|f| (format!("{f:?}"), f.on(windows)))
            .collect(),
    }
}

#[cfg(windows)]
fn read() -> Windows {
    use crate::tweaks::{sys, Hive, Val};
    const KEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let build = match sys::read(Hive::Machine, KEY, "CurrentBuildNumber") {
        Val::Sz(b) => b.trim().parse().unwrap_or(0),
        _ => 0,
    };
    let revision = match sys::read(Hive::Machine, KEY, "UBR") {
        Val::Dword(r) => r,
        _ => 0,
    };
    let text = |name: &str| match sys::read(Hive::Machine, KEY, name) {
        Val::Sz(v) => v.trim().to_owned(),
        _ => String::new(),
    };
    Windows {
        build,
        revision,
        version: text("DisplayVersion"),
        edition: text("EditionID"),
    }
}

#[cfg(not(windows))]
fn read() -> Windows {
    Windows {
        build: 0,
        revision: 0,
        version: String::new(),
        edition: String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_read_from_this_windows() {
        let this = Windows::this();
        // A supported Windows: 10 22H2 or 11.
        assert!(this.build >= 19045, "{this:?}");
        assert_eq!(this.is_11(), this.build >= 22000);
        let table = table(this);
        assert_eq!(table.features.len(), Feature::ALL.len());
        let json = serde_json::to_value(&table).unwrap();
        assert_eq!(json["windows"]["build"], this.build);
        assert!(json["features"].is_object());
        assert!(!this.edition.is_empty(), "{this:?}");
    }

    #[test]
    fn each_windows_shows_its_own_tweaks() {
        let windows = |build: u32, edition: &str| Windows {
            build,
            revision: 0,
            version: String::new(),
            edition: edition.into(),
        };
        let shows = |f: Feature, w: &Windows| f.on(w) == Availability::Available;
        let home_10 = windows(19045, "Core");
        let pro_11 = windows(26100, "Professional");
        assert!(shows(Feature::Windows10Tweaks, &home_10));
        assert!(!shows(Feature::Windows11Tweaks, &home_10));
        assert!(!shows(Feature::Windows10Tweaks, &pro_11));
        assert!(shows(Feature::Windows11Tweaks, &pro_11));
        for e in [
            "Core",
            "CoreSingleLanguage",
            "Professional",
            "ProfessionalWorkstation",
            "",
        ] {
            assert!(!shows(Feature::EnterpriseTweaks, &windows(26100, e)), "{e}");
        }
        for e in [
            "Enterprise",
            "EnterpriseS",
            "IoTEnterprise",
            "Education",
            "EducationN",
        ] {
            assert!(shows(Feature::EnterpriseTweaks, &windows(26100, e)), "{e}");
        }
    }
}
