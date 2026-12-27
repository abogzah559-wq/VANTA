//! Prayer times for a place and a day, worked out on this PC from the sun's
//! position: nothing is asked of the internet. The place is the city chosen
//! for the weather.
//!
//! The sums are the standard ones (the sun's declination and the equation
//! of time from the day's Julian date, then the hour angle for each
//! prayer's sun altitude); the conventions (which angle for Fajr and Isha)
//! are the published ones of each authority.

use serde::{Deserialize, Serialize};

/// Whose angles for Fajr and Isha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    /// Umm al-Qura, Makkah: Fajr 18.5°, Isha 90 minutes after Maghrib.
    #[default]
    UmmAlQura,
    /// Muslim World League: 18° and 17°.
    MuslimWorldLeague,
    /// Egyptian General Authority of Survey: 19.5° and 17.5°.
    Egyptian,
    /// University of Islamic Sciences, Karachi: 18° and 18°.
    Karachi,
    /// Islamic Society of North America: 15° and 15°.
    NorthAmerica,
}

impl Method {
    pub const ALL: [Method; 5] = [
        Method::UmmAlQura,
        Method::MuslimWorldLeague,
        Method::Egyptian,
        Method::Karachi,
        Method::NorthAmerica,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Method::UmmAlQura => "Umm al-Qura",
            Method::MuslimWorldLeague => "Muslim World League",
            Method::Egyptian => "Egyptian Authority",
            Method::Karachi => "Karachi",
            Method::NorthAmerica => "North America (ISNA)",
        }
    }

    /// Fajr's angle, and Isha's: an angle or minutes after Maghrib (Umm
    /// al-Qura's are more in Ramadan).
    fn angles(self, ramadan: bool) -> (f64, Result<f64, f64>) {
        match self {
            Method::UmmAlQura => (18.5, Err(if ramadan { 120.0 } else { 90.0 })),
            Method::MuslimWorldLeague => (18.0, Ok(17.0)),
            Method::Egyptian => (19.5, Ok(17.5)),
            Method::Karachi => (18.0, Ok(18.0)),
            Method::NorthAmerica => (15.0, Ok(15.0)),
        }
    }
}

/// The day's six times, as minutes after local midnight.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Times {
    pub fajr: f64,
    pub sunrise: f64,
    pub dhuhr: f64,
    pub asr: f64,
    pub maghrib: f64,
    pub isha: f64,
    /// The sun doesn't go down far enough for Fajr's or Isha's angle, or
    /// only deep in the night: a part of the night was taken ([`FAR`]).
    pub estimated: bool,
}

impl Times {
    /// The five prayers and sunrise in the day's order, with their names.
    pub fn list(&self) -> [(&'static str, f64); 6] {
        [
            ("Fajr", self.fajr),
            ("Sunrise", self.sunrise),
            ("Dhuhr", self.dhuhr),
            ("Asr", self.asr),
            ("Maghrib", self.maghrib),
            ("Isha", self.isha),
        ]
    }

    /// The next prayer after `minute` of the day (sunrise is no prayer):
    /// its name and how many minutes away. After Isha it is tomorrow's
    /// Fajr, taken as today's time a day on.
    pub fn next(&self, minute: f64) -> (&'static str, f64) {
        self.list()
            .into_iter()
            .filter(|(name, _)| *name != "Sunrise")
            .find(|(_, at)| *at > minute)
            .map_or(("Fajr", self.fajr + 1440.0 - minute), |(name, at)| {
                (name, at - minute)
            })
    }
}

fn sin(d: f64) -> f64 {
    d.to_radians().sin()
}
fn cos(d: f64) -> f64 {
    d.to_radians().cos()
}
fn tan(d: f64) -> f64 {
    d.to_radians().tan()
}

/// Days since 1 January 2000, noon, for a calendar date.
fn days_2000(year: i32, month: u32, day: u32) -> f64 {
    let (y, m) = if month <= 2 {
        (year - 1, month + 12)
    } else {
        (year, month)
    };
    let a = (f64::from(y) / 100.0).floor();
    let b = 2.0 - a + (a / 4.0).floor();
    let jd = (365.25 * (f64::from(y) + 4716.0)).floor()
        + (30.6001 * (f64::from(m) + 1.0)).floor()
        + f64::from(day)
        + b
        - 1524.5;
    jd - 2_451_545.0
}

/// The sun's declination (degrees) and the equation of time (hours).
fn sun(d: f64) -> (f64, f64) {
    let g = (357.529 + 0.985_600_28 * d).rem_euclid(360.0);
    let q = (280.459 + 0.985_647_36 * d).rem_euclid(360.0);
    let l = (q + 1.915 * sin(g) + 0.020 * sin(2.0 * g)).rem_euclid(360.0);
    let e = 23.439 - 0.000_000_36 * d;
    let ra = (cos(e) * sin(l))
        .atan2(cos(l))
        .to_degrees()
        .rem_euclid(360.0)
        / 15.0;
    let decl = (sin(e) * sin(l)).asin().to_degrees();
    let mut eqt = q / 15.0 - ra;
    if eqt > 12.0 {
        eqt -= 24.0;
    } else if eqt < -12.0 {
        eqt += 24.0;
    }
    (decl, eqt)
}

/// Hours between noon and the sun standing `altitude` degrees above the
/// horizon; `None` where it never does that day (far north or south).
fn hour_angle(altitude: f64, lat: f64, decl: f64) -> Option<f64> {
    let x = (sin(altitude) - sin(lat) * sin(decl)) / (cos(lat) * cos(decl));
    (-1.0..=1.0)
        .contains(&x)
        .then(|| x.acos().to_degrees() / 15.0)
}

/// This far from the equator, degrees, the sun hardly goes down in summer.
/// Fajr is then no earlier before sunrise, and Isha no later after Maghrib,
/// than the angle's sixtieth of the night, the rule most timetables of the
/// north go by.
const FAR: f64 = 48.0;

/// The times for a date at a place. `offset` is the place's clock against
/// UTC in minutes; `hanafi` takes Asr when a shadow is twice its object.
/// `None` where the sun doesn't rise and set that day.
pub fn times(
    (year, month, day): (i32, u32, u32),
    lat: f64,
    lon: f64,
    offset: i32,
    method: Method,
    hanafi: bool,
    ramadan: bool,
) -> Option<Times> {
    if !(-66.0..=66.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    let zone = f64::from(offset) / 60.0;
    // The sun as it is at the place's own noon.
    let d = days_2000(year, month, day) + 0.5 - lon / 360.0;
    let (decl, eqt) = sun(d);
    let noon = 12.0 + zone - lon / 15.0 - eqt;
    // Sunrise and sunset: the sun's top edge on the horizon, through air.
    let rise = hour_angle(-0.833, lat, decl)?;
    let (fajr_angle, isha) = method.angles(ramadan);
    // From noon to the sun `angle` under the horizon.
    let night = 24.0 - 2.0 * rise;
    let mut estimated = false;
    let mut dark = |angle: f64| {
        let part = rise + angle / 60.0 * night;
        match hour_angle(-angle, lat, decl) {
            Some(h) if h <= part || lat.abs() <= FAR => h,
            _ => {
                estimated = true;
                part
            }
        }
    };
    let fajr = dark(fajr_angle);
    let shadow = if hanafi { 2.0 } else { 1.0 };
    let asr_alt = (1.0 / (shadow + tan((lat - decl).abs())))
        .atan()
        .to_degrees();
    let asr = hour_angle(asr_alt, lat, decl)?;
    let maghrib = noon + rise;
    let isha = match isha {
        Ok(angle) => noon + dark(angle),
        Err(minutes) => maghrib + minutes / 60.0,
    };
    Some(Times {
        fajr: (noon - fajr) * 60.0,
        sunrise: (noon - rise) * 60.0,
        // A minute past the sun's highest, as the timetables print it.
        dhuhr: noon * 60.0 + 1.0,
        asr: (noon + asr) * 60.0,
        maghrib: maghrib * 60.0,
        isha: isha * 60.0,
        estimated,
    })
}

/// Minutes of the day as a clock reads them: "5:07" or "17:07".
pub fn clock(minutes: f64, hour24: bool) -> String {
    let total = (minutes.round() as i64).rem_euclid(1440);
    let (h, m) = (total / 60, total % 60);
    if hour24 {
        format!("{h}:{m:02}")
    } else {
        format!("{}:{m:02}", (h + 11) % 12 + 1)
    }
}

/// How long until something, in words' numbers: (hours, minutes).
pub fn away(minutes: f64) -> (u32, u32) {
    let total = minutes.max(0.0).ceil() as u32;
    (total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: f64, hour: u32, minute: u32, within: f64) -> bool {
        (got - f64::from(hour * 60 + minute)).abs() <= within
    }

    #[test]
    fn makkah_matches_the_umm_al_qura_timetable() {
        // 1 January 2025, Makkah (21.4225 N, 39.8262 E, UTC+3): the
        // published timetable has Fajr 5:38, sunrise 6:58, Dhuhr 12:24,
        // Asr 15:27, Maghrib 17:50, Isha 19:20.
        let t = times(
            (2025, 1, 1),
            21.4225,
            39.8262,
            180,
            Method::UmmAlQura,
            false,
            false,
        )
        .unwrap();
        assert!(near(t.fajr, 5, 38, 3.0), "fajr {}", t.fajr);
        assert!(near(t.sunrise, 6, 58, 3.0), "sunrise {}", t.sunrise);
        assert!(near(t.dhuhr, 12, 24, 3.0), "dhuhr {}", t.dhuhr);
        assert!(near(t.asr, 15, 27, 3.0), "asr {}", t.asr);
        assert!(near(t.maghrib, 17, 50, 3.0), "maghrib {}", t.maghrib);
        assert!(near(t.isha, 19, 20, 3.0), "isha {}", t.isha);
    }

    /// Isha is two hours after Maghrib in Ramadan by Umm al-Qura's, and by
    /// no other.
    #[test]
    fn isha_is_later_in_ramadan_by_umm_al_quras() {
        let after = |method, ramadan| {
            let t = times((2025, 3, 10), 24.7136, 46.6753, 180, method, false, ramadan).unwrap();
            (t.isha - t.maghrib).round()
        };
        assert_eq!(after(Method::UmmAlQura, false), 90.0);
        assert_eq!(after(Method::UmmAlQura, true), 120.0);
        let other = after(Method::Karachi, false);
        assert_eq!(after(Method::Karachi, true), other);
    }

    /// In June the sun doesn't go 18 degrees under London's horizon: there
    /// were no times at all.
    #[test]
    fn the_north_has_its_times_in_summer() {
        let london = |m, d| {
            let method = Method::MuslimWorldLeague;
            times((2026, m, d), 51.5072, -0.1276, 60, method, false, false).unwrap()
        };
        let june = london(6, 21);
        assert!(june.estimated);
        assert!(near(june.sunrise, 4, 43, 3.0), "{june:?}");
        assert!(near(june.fajr, 2, 30, 5.0), "{june:?}");
        assert!(near(june.isha, 23, 26, 5.0), "{june:?}");
        assert!(!london(12, 21).estimated);
        // From one day to the next nothing jumps.
        let mut before = london(3, 1);
        for (m, d) in (3..=10).flat_map(|m| (1..=28).map(move |d| (m, d))).skip(1) {
            let t = london(m, d);
            let gap = if d == 1 { 12.0 } else { 4.0 };
            assert!((t.fajr - before.fajr).abs() < gap, "{m}/{d}");
            assert!((t.isha - before.isha).abs() < gap, "{m}/{d}");
            before = t;
        }
    }

    #[test]
    fn the_days_order_holds_and_hanafi_asr_is_later() {
        let t = times(
            (2026, 6, 21),
            30.0444,
            31.2357,
            180,
            Method::Egyptian,
            false,
            false,
        )
        .unwrap();
        let l = t.list();
        assert!(l.windows(2).all(|w| w[0].1 < w[1].1), "{l:?}");
        let egypt = Method::Egyptian;
        let h = times((2026, 6, 21), 30.0444, 31.2357, 180, egypt, true, false).unwrap();
        assert!(h.asr > t.asr + 30.0);
    }

    #[test]
    fn the_next_prayer_skips_sunrise_and_wraps_to_fajr() {
        let t = Times {
            fajr: 300.0,
            sunrise: 380.0,
            dhuhr: 720.0,
            asr: 930.0,
            maghrib: 1080.0,
            isha: 1170.0,
            estimated: false,
        };
        assert_eq!(t.next(310.0), ("Dhuhr", 410.0));
        assert_eq!(t.next(0.0), ("Fajr", 300.0));
        assert_eq!(t.next(1200.0), ("Fajr", 540.0));
    }

    #[test]
    fn clocks_and_waits_read_right() {
        assert_eq!(clock(307.4, true), "5:07");
        assert_eq!(clock(1027.0, false), "5:07");
        assert_eq!(clock(5.0, false), "12:05");
        assert_eq!(clock(1440.0, true), "0:00");
        assert_eq!(away(61.2), (1, 2));
        assert_eq!(away(-5.0), (0, 0));
    }

    proptest::proptest! {
        /// Any place and day: no panic, and where there are times they are
        /// in the day's order.
        #[test]
        fn any_place_and_day(lat in -60.0f64..60.0, lon in -180.0f64..180.0, m in 1u32..=12, d in 1u32..=28, off in -720i32..=840) {
            for method in Method::ALL {
                if let Some(t) = times((2026, m, d), lat, lon, off, method, false, m == 3) {
                    proptest::prop_assert!(t.fajr < t.sunrise && t.sunrise < t.dhuhr && t.dhuhr < t.asr && t.asr < t.maghrib && t.maghrib < t.isha);
                }
            }
        }
    }
}
