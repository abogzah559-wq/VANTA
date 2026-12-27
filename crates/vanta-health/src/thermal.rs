//! Windows' thermal zones (`07` P7's Temperatures & fans): the
//! temperatures the computer's firmware gives Windows, and how much each
//! zone holds back the processors it cools.
//!
//! Read from Windows' `Thermal Zone Information` counters, without rights
//! and with no driver: `High Precision Temperature` (tenths of a kelvin)
//! and `% Passive Limit`, which Windows explains as "the current limit
//! this thermal zone is placing on the devices it controls": 100 leaves
//! them unconstrained; less slows them for heat. Many desktop boards give
//! no zone, or one that never changes; laptops give the ones their fans
//! follow.

/// One thermal zone, as Windows names it (`\_TZ.TZ01`).
#[derive(Debug, Clone, PartialEq)]
pub struct Zone {
    pub name: String,
    pub celsius: f64,
    /// The performance it allows the devices it cools, in percent.
    pub limit: f64,
}

/// Tenths of a kelvin, as the counter gives them, in degrees Celsius; none
/// for no reading (0) or one no computer part reaches.
pub fn celsius(tenths_kelvin: f64) -> Option<f64> {
    let c = tenths_kelvin / 10.0 - 273.15;
    (tenths_kelvin > 0.0 && (1.0..=150.0).contains(&c)).then_some(c)
}

/// The hottest zone's temperature, and the most any zone holds back:
/// the lowest limit.
pub fn summary(zones: &[Zone]) -> (Option<f64>, Option<f64>) {
    let hottest = zones.iter().map(|z| z.celsius).reduce(f64::max);
    let limit = zones.iter().map(|z| z.limit).reduce(f64::min);
    (hottest, limit)
}

/// Whether a zone's limit slows what it cools (below 100 %, by more than
/// the counter's rounding).
pub fn slows(limit: f64) -> bool {
    limit < 99.5
}

#[cfg(windows)]
pub use self::windows::Zones;

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use super::{celsius, Zone};
    use crate::pdh::{double, values, Query};
    use std::collections::HashMap;
    use windows::core::w;
    use windows::Win32::System::Performance::{PDH_FMT_DOUBLE, PDH_HCOUNTER};

    /// The zones' counters, opened once and read each time they are
    /// wanted.
    pub struct Zones {
        query: Query,
        temperature: PDH_HCOUNTER,
        limit: PDH_HCOUNTER,
    }

    // SAFETY: PDH's handles are plain values; PDH serialises calls on one
    // query, and a `Zones` is used by one thread at a time (`&mut`).
    unsafe impl Send for Zones {}

    impl Zones {
        /// None when Windows has no thermal zone counters.
        pub fn open() -> Option<Zones> {
            let query = Query::open()?;
            let temperature = query.add(w!(
                r"\Thermal Zone Information(*)\High Precision Temperature"
            ))?;
            let limit = query.add(w!(r"\Thermal Zone Information(*)\% Passive Limit"))?;
            Some(Zones {
                query,
                temperature,
                limit,
            })
        }

        /// The zones now, those with a temperature a computer's part can
        /// have.
        pub fn read(&mut self) -> Vec<Zone> {
            if !self.query.collect() {
                return Vec::new();
            }
            let limits: HashMap<String, f64> = values(self.limit, PDH_FMT_DOUBLE, double)
                .into_iter()
                .collect();
            values(self.temperature, PDH_FMT_DOUBLE, double)
                .into_iter()
                .filter_map(|(name, tenths)| {
                    Some(Zone {
                        celsius: celsius(tenths)?,
                        limit: limits.get(&name).copied().unwrap_or(100.0),
                        name,
                    })
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tenths_of_a_kelvin_in_celsius() {
        assert!((celsius(3271.0).unwrap() - 53.95).abs() < 1e-9);
        assert_eq!(celsius(0.0), None, "no reading");
        assert_eq!(celsius(2731.5), None, "0 °C: no part of a running computer");
        assert_eq!(celsius(5000.0), None, "227 °C");
    }

    #[test]
    fn the_hottest_zone_and_the_most_held_back() {
        let z = |c: f64, limit: f64| Zone {
            name: String::new(),
            celsius: c,
            limit,
        };
        assert_eq!(summary(&[]), (None, None));
        assert_eq!(
            summary(&[z(48.0, 100.0), z(61.5, 100.0), z(55.0, 80.0)]),
            (Some(61.5), Some(80.0))
        );
        assert!(!slows(100.0));
        assert!(!slows(99.6));
        assert!(slows(80.0));
    }
}
