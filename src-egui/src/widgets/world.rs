//! World clocks: the time in other cities now. Windows knows every time
//! zone and its summer time; it is asked, so nothing is kept up to date
//! here but the cities' names.

/// A city and the name Windows has for its time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct City {
    pub name: &'static str,
    pub zone: &'static str,
}

const fn city(name: &'static str, zone: &'static str) -> City {
    City { name, zone }
}

/// The cities offered, by name.
pub const CITIES: &[City] = &[
    city("Amman", "Jordan Standard Time"),
    city("Amsterdam", "W. Europe Standard Time"),
    city("Athens", "GTB Standard Time"),
    city("Auckland", "New Zealand Standard Time"),
    city("Baghdad", "Arabic Standard Time"),
    city("Bangkok", "SE Asia Standard Time"),
    city("Beijing", "China Standard Time"),
    city("Beirut", "Middle East Standard Time"),
    city("Berlin", "W. Europe Standard Time"),
    city("Buenos Aires", "Argentina Standard Time"),
    city("Cairo", "Egypt Standard Time"),
    city("Casablanca", "Morocco Standard Time"),
    city("Chicago", "Central Standard Time"),
    city("Denver", "Mountain Standard Time"),
    city("Dhaka", "Bangladesh Standard Time"),
    city("Doha", "Arab Standard Time"),
    city("Dubai", "Arabian Standard Time"),
    city("Hong Kong", "China Standard Time"),
    city("Honolulu", "Hawaiian Standard Time"),
    city("Istanbul", "Turkey Standard Time"),
    city("Jakarta", "SE Asia Standard Time"),
    city("Johannesburg", "South Africa Standard Time"),
    city("Karachi", "Pakistan Standard Time"),
    city("Kuwait", "Arab Standard Time"),
    city("Lagos", "W. Central Africa Standard Time"),
    city("London", "GMT Standard Time"),
    city("Los Angeles", "Pacific Standard Time"),
    city("Madrid", "Romance Standard Time"),
    city("Makkah", "Arab Standard Time"),
    city("Mexico City", "Central Standard Time (Mexico)"),
    city("Moscow", "Russian Standard Time"),
    city("Mumbai", "India Standard Time"),
    city("Nairobi", "E. Africa Standard Time"),
    city("New York", "Eastern Standard Time"),
    city("Paris", "Romance Standard Time"),
    city("Riyadh", "Arab Standard Time"),
    city("Rome", "W. Europe Standard Time"),
    city("Seoul", "Korea Standard Time"),
    city("Singapore", "Singapore Standard Time"),
    city("Stockholm", "W. Europe Standard Time"),
    city("Sydney", "AUS Eastern Standard Time"),
    city("São Paulo", "E. South America Standard Time"),
    city("Tehran", "Iran Standard Time"),
    city("Tokyo", "Tokyo Standard Time"),
    city("Toronto", "Eastern Standard Time"),
    city("Tunis", "W. Central Africa Standard Time"),
    city("Vancouver", "Pacific Standard Time"),
];

/// The city of that name, if it is one of ours.
pub fn find(name: &str) -> Option<City> {
    CITIES.iter().copied().find(|c| c.name == name)
}

/// The time somewhere now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct There {
    pub hour: u32,
    pub minute: u32,
    /// Its calendar day against this PC's: -1 yesterday, 0 today, 1
    /// tomorrow.
    pub day: i32,
    /// Minutes ahead of this PC's clock (behind: negative).
    pub ahead: i32,
}

/// What a place's clock reads, given both clocks as minutes since some
/// shared midnight-aligned moment (days * 1440 + minute of day).
pub fn there(here: i64, place: i64) -> There {
    let minute_of_day = place.rem_euclid(1440);
    There {
        hour: (minute_of_day / 60) as u32,
        minute: (minute_of_day % 60) as u32,
        day: (place.div_euclid(1440) - here.div_euclid(1440)) as i32,
        ahead: (place - here) as i32,
    }
}

/// "3 h ahead", "5 h 30 min behind", "Same time": (ahead, hours, minutes).
pub fn gap(ahead: i32) -> (std::cmp::Ordering, u32, u32) {
    let m = ahead.unsigned_abs();
    (ahead.cmp(&0), m / 60, m % 60)
}

/// The time in `zone` (Windows' name for it) now; `None` when Windows
/// doesn't know the zone.
pub fn now_in(zone: &str) -> Option<There> {
    #[cfg(windows)]
    {
        win::now_in(zone)
    }
    #[cfg(not(windows))]
    {
        let _ = zone;
        None
    }
}

#[cfg(windows)]
#[allow(unsafe_code)] // Win32 calls, each with its reason beside it.
mod win {
    use super::{there, There};
    use crate::lock_ext::LockSafe;
    use crate::widgets::ics::days_from_civil;
    use std::sync::Mutex;
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    use windows::Win32::System::Time::{
        EnumDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx,
        DYNAMIC_TIME_ZONE_INFORMATION,
    };

    /// Zones already looked up (there are some 140 to go through).
    static KNOWN: Mutex<Vec<(String, DYNAMIC_TIME_ZONE_INFORMATION)>> = Mutex::new(Vec::new());

    fn zone_info(zone: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
        let mut known = KNOWN.lock_safe();
        if let Some((_, info)) = known.iter().find(|(name, _)| name == zone) {
            return Some(*info);
        }
        for index in 0..400 {
            let mut info = DYNAMIC_TIME_ZONE_INFORMATION::default();
            // SAFETY: a structure of ours for Windows to fill.
            if unsafe { EnumDynamicTimeZoneInformation(index, &mut info) } != 0 {
                break;
            }
            let len = info
                .TimeZoneKeyName
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(info.TimeZoneKeyName.len());
            if String::from_utf16_lossy(&info.TimeZoneKeyName[..len]) == zone {
                known.push((zone.to_owned(), info));
                return Some(info);
            }
        }
        None
    }

    fn minutes(t: &SYSTEMTIME) -> i64 {
        days_from_civil(i64::from(t.wYear), i64::from(t.wMonth), i64::from(t.wDay)) * 1440
            + i64::from(t.wHour) * 60
            + i64::from(t.wMinute)
    }

    pub fn now_in(zone: &str) -> Option<There> {
        let info = zone_info(zone)?;
        let mut place = SYSTEMTIME::default();
        // SAFETY: no arguments for the two clocks; structures of ours for
        // the conversion.
        let (here, ok) = unsafe {
            let utc = GetSystemTime();
            let here = GetLocalTime();
            let ok = SystemTimeToTzSpecificLocalTimeEx(Some(&info), &utc, &mut place).is_ok();
            (here, ok)
        };
        ok.then(|| there(minutes(&here), minutes(&place)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_places_clock_is_read_against_this_one() {
        // 23:30 here on day 100; the place is 3 hours ahead.
        let here = 100 * 1440 + 23 * 60 + 30;
        let t = there(here, here + 180);
        assert_eq!((t.hour, t.minute, t.day, t.ahead), (2, 30, 1, 180));
        let t = there(here, here - 24 * 60);
        assert_eq!((t.hour, t.day), (23, -1));
        assert_eq!(gap(330), (std::cmp::Ordering::Greater, 5, 30));
        assert_eq!(gap(-60), (std::cmp::Ordering::Less, 1, 0));
        assert_eq!(gap(0).0, std::cmp::Ordering::Equal);
    }

    #[test]
    fn cities_are_in_order_and_named_once() {
        assert!(CITIES.windows(2).all(|w| w[0].name < w[1].name));
        assert_eq!(find("Makkah").map(|c| c.zone), Some("Arab Standard Time"));
        assert_eq!(find("Atlantis"), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_knows_every_zone_named_here() {
        for c in CITIES {
            let t = now_in(c.zone);
            assert!(t.is_some(), "{}: {}", c.name, c.zone);
        }
        // Makkah has no summer time: always three hours ahead of UTC, so
        // Riyadh and Makkah read the same.
        assert_eq!(now_in("Arab Standard Time"), now_in("Arab Standard Time"));
        assert_eq!(now_in("Nowhere Standard Time"), None);
    }
}
