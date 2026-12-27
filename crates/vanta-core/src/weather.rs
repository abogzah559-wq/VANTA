//! VANTA's weather (`04` S3): what the user chose for it, the place it is
//! for, and Open-Meteo's forecast as VANTA asks for it, reads it and keeps
//! it (`_dev/research/S3-weather.md`, `_dev/decisions.md`). Plain text and
//! numbers, tested anywhere; the app asks the network and draws.
//!
//! Weather data by Open-Meteo.com (CC BY 4.0); place names from GeoNames
//! (CC BY 4.0), through Open-Meteo's geocoding.

use serde::{Deserialize, Serialize};

use crate::bar_look::Rgb;
use crate::clock::{Font, Plate, Weight};

/// What the forecast's terms ask to show beside its data, and where it
/// leads.
pub const ATTRIBUTION: &str = "Weather data by Open-Meteo.com";
pub const ATTRIBUTION_URL: &str = "https://open-meteo.com/";
/// What the place search's terms ask to show beside its results.
pub const PLACES_ATTRIBUTION: &str = "Location data based on GeoNames";

/// The forecast is asked for again after this long, seconds (`04` S3).
pub const REFRESH: u64 = 30 * 60;
/// After a failure the next try waits this long (0.1.0's).
pub const RETRY: u64 = 2 * 60;
/// A reading older than this shows dimmed: two refreshes were missed.
pub const STALE: u64 = 60 * 60;
/// A reading older than this is not shown (0.1.0's).
pub const USABLE: u64 = 3 * 60 * 60;
/// The hours the popover shows.
pub const HOURS: usize = 12;
/// The days asked for and shown.
pub const DAYS: usize = 7;

/// How the weather shows on the bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    /// The picture, a large temperature and the condition under it: his
    /// picture.
    #[default]
    Full,
    /// The picture and the temperature.
    Compact,
    /// The temperature and the condition, no picture.
    Text,
    /// The picture alone.
    Icon,
}

impl Style {
    pub fn has_picture(self) -> bool {
        self != Style::Text
    }

    pub fn has_temperature(self) -> bool {
        self != Style::Icon
    }

    pub fn has_words(self) -> bool {
        matches!(self, Style::Full | Style::Text)
    }
}

/// Degrees Celsius or Fahrenheit.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Unit {
    /// The region's measurement system.
    #[default]
    Windows,
    Celsius,
    Fahrenheit,
}

impl Unit {
    /// Whether it shows °F, `us` being the region's choice (the U.S.
    /// system).
    pub fn fahrenheit(self, us: bool) -> bool {
        match self {
            Unit::Windows => us,
            Unit::Celsius => false,
            Unit::Fahrenheit => true,
        }
    }
}

/// The place the weather is for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    /// Its region and country, to tell it from others of the same name.
    #[serde(default)]
    pub region: String,
    pub latitude: f64,
    pub longitude: f64,
    /// Read from Windows' location ("Use my location"), not searched.
    #[serde(default)]
    pub mine: bool,
}

impl Place {
    /// The same at 0.01° (Muelle's): close enough for a city's weather,
    /// and no closer is kept or sent.
    pub fn rounded(&self) -> Place {
        Place {
            latitude: hundredths(self.latitude),
            longitude: hundredths(self.longitude),
            ..self.clone()
        }
    }

    /// Whether `latitude` and `longitude` are on Earth.
    pub fn valid(&self) -> bool {
        self.latitude.is_finite()
            && self.longitude.is_finite()
            && (-90.0..=90.0).contains(&self.latitude)
            && (-180.0..=180.0).contains(&self.longitude)
    }

    /// Where it is, in hundredths of a degree: the same place for a
    /// forecast.
    pub fn spot(&self) -> (i32, i32) {
        (
            (self.latitude * 100.0).round() as i32,
            (self.longitude * 100.0).round() as i32,
        )
    }
}

fn hundredths(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// The weather as the user set it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Weather {
    /// The VANTA bar shows it.
    pub on: bool,
    pub style: Style,
    pub place: Option<Place>,
    pub unit: Unit,
    pub font: Font,
    pub weight: Weight,
    /// The temperature's (and the picture's) size, % ([`range::SIZE`]).
    pub size: u8,
    /// The condition's size, % ([`range::WORDS_SIZE`]).
    pub words_size: u8,
    /// `None`: the bar's text colour.
    pub temperature_colour: Option<Rgb>,
    /// `None`: the bar's text colour.
    pub words_colour: Option<Rgb>,
    pub plate: Plate,
    /// A solid plate's colour; `None`: dark on a dark bar, light on a
    /// light one.
    pub plate_colour: Option<Rgb>,
    pub plate_padding: u8,
    pub plate_radius: u8,
}

/// The ranges of the weather's numbers: the clock's.
pub mod range {
    use std::ops::RangeInclusive;

    pub const SIZE: RangeInclusive<u8> = crate::clock::range::SIZE;
    pub const WORDS_SIZE: RangeInclusive<u8> = crate::clock::range::DATE_SIZE;
    pub const PLATE_PADDING: RangeInclusive<u8> = crate::clock::range::PLATE_PADDING;
    pub const PLATE_RADIUS: RangeInclusive<u8> = crate::clock::range::PLATE_RADIUS;
}

/// Windows' own weather's family (his reference): it sets Arabic too, as
/// Windows' weather does.
pub const DEFAULT_FAMILY: &str = "Segoe UI";

impl Default for Weather {
    fn default() -> Self {
        let clock = crate::clock::Clock::default();
        Weather {
            on: false,
            style: Style::Full,
            place: None,
            unit: Unit::Windows,
            font: Font::Installed(DEFAULT_FAMILY.to_owned()),
            weight: Weight::Auto,
            size: 100,
            words_size: 100,
            temperature_colour: None,
            words_colour: None,
            plate: Plate::None,
            plate_colour: None,
            plate_padding: clock.plate_padding,
            plate_radius: clock.plate_radius,
        }
    }
}

impl Weather {
    /// The same, every number within its range and the place at 0.01°.
    pub fn clamped(&self) -> Weather {
        let keep = |v: u8, r: std::ops::RangeInclusive<u8>| v.clamp(*r.start(), *r.end());
        Weather {
            size: keep(self.size, range::SIZE),
            words_size: keep(self.words_size, range::WORDS_SIZE),
            plate_padding: keep(self.plate_padding, range::PLATE_PADDING),
            plate_radius: keep(self.plate_radius, range::PLATE_RADIUS),
            place: self
                .place
                .as_ref()
                .filter(|p| p.valid())
                .map(Place::rounded),
            ..self.clone()
        }
    }
}

/// The sky, in the twelve conditions VANTA draws (WMO's groups).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Condition {
    Clear,
    MostlyClear,
    PartlyCloudy,
    Cloudy,
    Fog,
    Drizzle,
    Rain,
    HeavyRain,
    FreezingRain,
    Snow,
    Showers,
    Thunderstorm,
}

impl Condition {
    pub const ALL: [Condition; 12] = [
        Condition::Clear,
        Condition::MostlyClear,
        Condition::PartlyCloudy,
        Condition::Cloudy,
        Condition::Fog,
        Condition::Drizzle,
        Condition::Rain,
        Condition::HeavyRain,
        Condition::FreezingRain,
        Condition::Snow,
        Condition::Showers,
        Condition::Thunderstorm,
    ];

    /// A WMO weather code's condition (an unknown code: cloudy).
    pub fn from_wmo(code: u16) -> Self {
        match code {
            0 => Condition::Clear,
            1 => Condition::MostlyClear,
            2 => Condition::PartlyCloudy,
            3 => Condition::Cloudy,
            45 | 48 => Condition::Fog,
            51 | 53 | 55 => Condition::Drizzle,
            61 | 63 => Condition::Rain,
            65 => Condition::HeavyRain,
            56 | 57 | 66 | 67 => Condition::FreezingRain,
            71 | 73 | 75 | 77 | 85 | 86 => Condition::Snow,
            80..=82 => Condition::Showers,
            95 | 96 | 99 => Condition::Thunderstorm,
            _ => Condition::Cloudy,
        }
    }

    /// The condition in words (English; the locale files translate it),
    /// by day or by night.
    pub fn words(self, day: bool) -> &'static str {
        match self {
            Condition::Clear if day => "Sunny",
            Condition::Clear => "Clear sky",
            Condition::MostlyClear => "Mostly clear",
            Condition::PartlyCloudy => "Partly cloudy",
            Condition::Cloudy => "Cloudy",
            Condition::Fog => "Fog",
            Condition::Drizzle => "Drizzle",
            Condition::Rain => "Rain",
            Condition::HeavyRain => "Heavy rain",
            Condition::FreezingRain => "Freezing rain",
            Condition::Snow => "Snow",
            Condition::Showers => "Showers",
            Condition::Thunderstorm => "Thunderstorm",
        }
    }

    /// Whether the sun (or the moon) shows in its picture.
    pub fn sky(self) -> bool {
        matches!(
            self,
            Condition::Clear
                | Condition::MostlyClear
                | Condition::PartlyCloudy
                | Condition::Showers
        )
    }
}

/// The weather now.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Now {
    /// When it was measured, seconds since 1970.
    pub time: i64,
    pub celsius: f32,
    pub feels_like: Option<f32>,
    pub condition: Condition,
    pub day: bool,
}

/// One hour of the forecast.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hour {
    /// Its start, seconds since 1970.
    pub time: i64,
    pub celsius: f32,
    pub condition: Condition,
    pub day: bool,
    /// The chance of rain, %.
    pub rain: Option<u8>,
}

/// One day of the forecast.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Day {
    /// Its start at the place, seconds since 1970.
    pub time: i64,
    pub condition: Condition,
    pub high: f32,
    pub low: f32,
    pub sunrise: Option<i64>,
    pub sunset: Option<i64>,
    pub rain: Option<u8>,
}

/// A forecast for a place, as read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Forecast {
    /// When it was read, seconds since 1970.
    pub read: i64,
    /// The place it is for ([`Place::spot`]).
    pub spot: (i32, i32),
    /// The place's offset from UTC, seconds.
    pub offset: i32,
    pub now: Now,
    /// From the hour before now, the next two days.
    pub hours: Vec<Hour>,
    pub days: Vec<Day>,
}

/// Why a forecast could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unreadable {
    /// Not the answer asked for.
    Shape,
    /// Its time is hours old or in the future.
    Time,
}

/// The address asked for `place`'s forecast.
pub fn forecast_url(place: &Place) -> String {
    let p = place.rounded();
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}\
         &timezone=auto&timeformat=unixtime&forecast_days={DAYS}\
         &current=temperature_2m,apparent_temperature,weather_code,is_day\
         &hourly=temperature_2m,weather_code,is_day,precipitation_probability\
         &daily=weather_code,temperature_2m_max,temperature_2m_min,sunrise,sunset,precipitation_probability_max",
        p.latitude, p.longitude
    )
}

fn number(v: &serde_json::Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

fn column<'a>(block: &'a serde_json::Value, key: &str) -> Option<&'a Vec<serde_json::Value>> {
    block.get(key)?.as_array()
}

fn code(v: &serde_json::Value) -> Option<Condition> {
    Some(Condition::from_wmo(u16::try_from(v.as_u64()?).ok()?))
}

fn percent(v: Option<&serde_json::Value>) -> Option<u8> {
    v.and_then(number)
        .map(|p| p.clamp(0.0, 100.0).round() as u8)
}

/// The forecast in Open-Meteo's answer for `place`, read at `read`
/// (seconds since 1970). Its time must be within 3 hours before `read`
/// and 15 minutes after (Muelle's).
pub fn parse_forecast(json: &str, place: &Place, read: i64) -> Result<Forecast, Unreadable> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| Unreadable::Shape)?;
    let shape = Unreadable::Shape;
    let offset = v
        .get("utc_offset_seconds")
        .and_then(serde_json::Value::as_i64)
        .and_then(|o| i32::try_from(o).ok())
        .unwrap_or(0);
    let c = v.get("current").ok_or(shape)?;
    let time = c
        .get("time")
        .and_then(serde_json::Value::as_i64)
        .ok_or(shape)?;
    if time < read - 3 * 3600 || time > read + 15 * 60 {
        return Err(Unreadable::Time);
    }
    let now = Now {
        time,
        celsius: c.get("temperature_2m").and_then(number).ok_or(shape)? as f32,
        feels_like: c
            .get("apparent_temperature")
            .and_then(number)
            .map(|f| f as f32),
        condition: c.get("weather_code").and_then(code).ok_or(shape)?,
        day: c.get("is_day").and_then(serde_json::Value::as_u64) != Some(0),
    };
    let mut hours = Vec::new();
    if let Some(h) = v.get("hourly") {
        let (Some(times), Some(temps), Some(codes)) = (
            column(h, "time"),
            column(h, "temperature_2m"),
            column(h, "weather_code"),
        ) else {
            return Err(shape);
        };
        let days = column(h, "is_day");
        let rain = column(h, "precipitation_probability");
        for (i, t) in times.iter().enumerate() {
            let Some(t) = t.as_i64() else { continue };
            if t < now.time - 3600 || hours.len() >= 48 {
                continue;
            }
            let (Some(celsius), Some(condition)) =
                (temps.get(i).and_then(number), codes.get(i).and_then(code))
            else {
                continue;
            };
            hours.push(Hour {
                time: t,
                celsius: celsius as f32,
                condition,
                day: days.and_then(|d| d.get(i)?.as_u64()) != Some(0),
                rain: percent(rain.and_then(|r| r.get(i))),
            });
        }
    }
    let mut days = Vec::new();
    if let Some(d) = v.get("daily") {
        let (Some(times), Some(codes), Some(highs), Some(lows)) = (
            column(d, "time"),
            column(d, "weather_code"),
            column(d, "temperature_2m_max"),
            column(d, "temperature_2m_min"),
        ) else {
            return Err(shape);
        };
        let rises = column(d, "sunrise");
        let sets = column(d, "sunset");
        let rain = column(d, "precipitation_probability_max");
        for (i, t) in times.iter().enumerate().take(DAYS) {
            let (Some(t), Some(condition), Some(high), Some(low)) = (
                t.as_i64(),
                codes.get(i).and_then(code),
                highs.get(i).and_then(number),
                lows.get(i).and_then(number),
            ) else {
                continue;
            };
            days.push(Day {
                time: t,
                condition,
                high: high as f32,
                low: low as f32,
                sunrise: rises.and_then(|r| r.get(i)?.as_i64()),
                sunset: sets.and_then(|s| s.get(i)?.as_i64()),
                rain: percent(rain.and_then(|r| r.get(i))),
            });
        }
    }
    Ok(Forecast {
        read,
        spot: place.spot(),
        offset,
        now,
        hours,
        days,
    })
}

/// `text` for an address's query: unreserved characters as they are, the
/// rest as `%XX` of its UTF-8 bytes.
pub fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The address that answers with the places called `query`, named in
/// `language` (`en`, `ar`).
pub fn search_url(query: &str, language: &str) -> String {
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language={}&format=json",
        encode(query.trim()),
        encode(language)
    )
}

/// The places in the search's answer (none found: an empty list), their
/// region and country joined by `separator`.
pub fn parse_places(json: &str, separator: &str) -> Option<Vec<Place>> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let Some(results) = v.get("results") else {
        return v.is_object().then(Vec::new);
    };
    let text = |r: &serde_json::Value, key: &str| {
        r.get(key)
            .and_then(serde_json::Value::as_str)
            // Some names carry invisible direction marks.
            .map(|s| {
                s.trim_matches(|c: char| {
                    c.is_whitespace() || ('\u{200e}'..='\u{200f}').contains(&c)
                })
                .to_owned()
            })
            .filter(|s| !s.is_empty())
    };
    Some(
        results
            .as_array()?
            .iter()
            .filter_map(|r| {
                let name = text(r, "name")?;
                let mut region: Vec<String> = Vec::new();
                for part in [text(r, "admin1"), text(r, "country")]
                    .into_iter()
                    .flatten()
                {
                    if part != name && !region.contains(&part) {
                        region.push(part);
                    }
                }
                let place = Place {
                    name,
                    region: region.join(separator),
                    latitude: r.get("latitude").and_then(number)?,
                    longitude: r.get("longitude").and_then(number)?,
                    mine: false,
                };
                place.valid().then(|| place.rounded())
            })
            .collect(),
    )
}

/// `celsius` in whole degrees of the unit shown.
pub fn degrees(celsius: f32, fahrenheit: bool) -> i32 {
    let v = if fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    // -0.4 is "0°", not "-0°".
    let r = v.round();
    if r == 0.0 {
        0
    } else {
        r as i32
    }
}

/// The temperature as the bar shows it: "26°C".
pub fn temperature(celsius: f32, fahrenheit: bool) -> String {
    format!(
        "{}°{}",
        degrees(celsius, fahrenheit),
        if fahrenheit { 'F' } else { 'C' }
    )
}

/// The temperature without its unit: "26°".
pub fn short_temperature(celsius: f32, fahrenheit: bool) -> String {
    format!("{}°", degrees(celsius, fahrenheit))
}

/// What shows when there is no reading, left to right in either language
/// (a left-to-right mark first: in an Arabic line it read "°--").
pub const NO_TEMPERATURE: &str = "\u{200E}--°";

/// How old a reading is to the eye.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    Fresh,
    /// Shown dimmed.
    Stale,
    /// Not shown.
    Gone,
}

/// How old a forecast read at `read` is at `now` (seconds since 1970).
pub fn age(read: i64, now: i64) -> Age {
    let old = now.saturating_sub(read);
    if old > USABLE as i64 || old < -(15 * 60) {
        Age::Gone
    } else if old > STALE as i64 {
        Age::Stale
    } else {
        Age::Fresh
    }
}

/// Seconds until the forecast read at `read` is asked for again at `now`.
pub fn until_refresh(read: i64, now: i64) -> u64 {
    // The PC's clock was ahead when it came: it is not shown.
    if age(read, now) == Age::Gone {
        return 0;
    }
    let due = read.saturating_add(REFRESH as i64);
    u64::try_from(due.saturating_sub(now)).unwrap_or(0)
}

impl Forecast {
    /// The hours from the one `now` is in, at most [`HOURS`].
    pub fn next_hours(&self, now: i64) -> &[Hour] {
        let first = self
            .hours
            .iter()
            .position(|h| h.time + 3600 > now)
            .unwrap_or(self.hours.len());
        let end = (first + HOURS).min(self.hours.len());
        &self.hours[first..end]
    }

    /// The days from the one `now` is in at the place.
    pub fn next_days(&self, now: i64) -> &[Day] {
        // A day ends where the next begins: twice a year that is not after
        // 24 hours.
        let ends = |i: usize| match self.days.get(i + 1) {
            Some(next) => next.time,
            None => self.days[i].time + 86_400,
        };
        let first = (0..self.days.len())
            .find(|i| ends(*i) > now)
            .unwrap_or(self.days.len());
        &self.days[first..]
    }

    /// Whether it is for `place`.
    pub fn is_for(&self, place: &Place) -> bool {
        self.spot == place.spot()
    }

    /// The lowest low and the highest high of `days`: the scale their
    /// ranges are drawn on.
    pub fn span(days: &[Day]) -> Option<(f32, f32)> {
        let low = days.iter().map(|d| d.low).reduce(f32::min)?;
        let high = days.iter().map(|d| d.high).reduce(f32::max)?;
        Some((low, high))
    }
}

/// The hour and the minute of `time` at a place `offset` seconds from UTC.
pub fn local_time(time: i64, offset: i32) -> (u32, u32) {
    let t = (time + i64::from(offset)).rem_euclid(86_400);
    ((t / 3600) as u32, ((t % 3600) / 60) as u32)
}

/// The weekday of `time` at a place `offset` seconds from UTC, Monday 0
/// (1970-01-01 was a Thursday).
pub fn weekday(time: i64, offset: i32) -> u32 {
    let days = (time + i64::from(offset)).div_euclid(86_400);
    ((days + 3).rem_euclid(7)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_765_800_000;

    fn riyadh() -> Place {
        Place {
            name: "Riyadh".into(),
            region: "Riyadh Region, Saudi Arabia".into(),
            latitude: 24.68773,
            longitude: 46.72185,
            mine: false,
        }
    }

    fn answer(time: i64) -> String {
        let hours: Vec<i64> = (0..72)
            .map(|i| time - time % 3600 - 3 * 3600 + i * 3600)
            .collect();
        let days: Vec<i64> = (0..7)
            .map(|i| time - time % 86_400 + i * 86_400 - 10_800)
            .collect();
        serde_json::json!({
            "utc_offset_seconds": 10800,
            "current": {"time": time, "interval": 900, "temperature_2m": 26.4,
                        "apparent_temperature": 25.1, "weather_code": 2, "is_day": 1},
            "hourly": {"time": hours, "temperature_2m": vec![20.5; 72],
                       "weather_code": vec![61; 72], "is_day": vec![0; 72],
                       "precipitation_probability": vec![serde_json::Value::Null; 72]},
            "daily": {"time": days, "weather_code": [0, 1, 2, 3, 45, 95, 71],
                      "temperature_2m_max": [30.0, 31.0, 29.0, 28.0, 27.0, 26.0, 25.0],
                      "temperature_2m_min": [18.0, 19.0, 17.0, 16.0, 15.0, 14.0, 13.0],
                      "sunrise": vec![time - 20_000; 7], "sunset": vec![time + 20_000; 7],
                      "precipitation_probability_max": [0, 10, 20, 30, 40, 50, 60]}
        })
        .to_string()
    }

    #[test]
    fn the_forecast_is_read_from_open_meteos_answer() {
        let f = parse_forecast(&answer(NOW), &riyadh(), NOW + 60).unwrap();
        assert_eq!(f.offset, 10_800);
        assert_eq!(f.now.condition, Condition::PartlyCloudy);
        assert!(f.now.day);
        assert_eq!(f.now.feels_like, Some(25.1));
        assert_eq!(f.days.len(), 7);
        assert_eq!(f.days[5].condition, Condition::Thunderstorm);
        assert_eq!(f.days[1].rain, Some(10));
        // From the hour before now; null chances of rain are none.
        assert!(f.hours.iter().all(|h| h.time >= NOW - 3600));
        assert_eq!(f.hours[0].rain, None);
        assert!(!f.hours[0].day);
        assert!(f.is_for(&riyadh()));
        assert_eq!(f.next_hours(NOW).len(), HOURS);
        assert!(f.next_hours(NOW)[0].time <= NOW);
    }

    /// Open-Meteo's real answers, asked on 2026-12-15 with
    /// [`forecast_url`] and [`search_url`] for Riyadh.
    const REAL_FORECAST: &str = include_str!("../tests/data/open-meteo-forecast.json");
    const REAL_SEARCH: &str = include_str!("../tests/data/open-meteo-search-ar.json");

    #[test]
    fn open_meteos_real_answers_are_read() {
        let time = 1_797_319_800;
        let f = parse_forecast(REAL_FORECAST, &riyadh(), time + 60).unwrap();
        assert_eq!(f.offset, 10_800);
        assert_eq!(f.now.time, time);
        assert_eq!(f.days.len(), DAYS);
        assert!(f
            .days
            .iter()
            .all(|d| d.sunrise.is_some() && d.sunset.is_some()));
        assert!(f.days.iter().all(|d| d.low <= d.high));
        assert_eq!(f.next_hours(time).len(), HOURS);
        assert_eq!(f.next_days(time).len(), DAYS);
        // The day starts at the place's midnight.
        assert_eq!(local_time(f.days[0].time, f.offset), (0, 0));
        let places = parse_places(REAL_SEARCH, "، ").unwrap();
        assert_eq!(places[0].name, "الرياض");
        // Its region came with an invisible direction mark.
        assert_eq!(places[0].region, "منطقة الرياض، المملكة العربية السعودية");
        assert_eq!(places[0].spot(), (2469, 4672));
    }

    #[test]
    fn an_old_or_future_or_odd_answer_is_refused() {
        let place = riyadh();
        assert_eq!(
            parse_forecast(&answer(NOW - 4 * 3600), &place, NOW),
            Err(Unreadable::Time)
        );
        assert_eq!(
            parse_forecast(&answer(NOW + 3600), &place, NOW),
            Err(Unreadable::Time)
        );
        assert_eq!(
            parse_forecast("<html>", &place, NOW),
            Err(Unreadable::Shape)
        );
        assert_eq!(parse_forecast("{}", &place, NOW), Err(Unreadable::Shape));
    }

    #[test]
    fn the_address_asks_at_a_hundredth_of_a_degree() {
        let url = forecast_url(&riyadh());
        assert!(url.contains("latitude=24.69&longitude=46.72"), "{url}");
        assert!(url.contains("forecast_days=7"));
        assert!(url.contains("timeformat=unixtime"));
        assert!(!url.contains("fahrenheit"));
        let search = search_url(" الرياض ", "ar");
        assert_eq!(
            search,
            "https://geocoding-api.open-meteo.com/v1/search?name=%D8%A7%D9%84%D8%B1%D9%8A%D8%A7%D8%B6&count=8&language=ar&format=json"
        );
    }

    #[test]
    fn places_are_read_with_their_region_and_country() {
        let json = r#"{"results":[
            {"name":"Riyadh","latitude":24.68773,"longitude":46.72185,"country":"Saudi Arabia","admin1":"Riyadh Region"},
            {"name":"‏Monaco","latitude":43.73,"longitude":7.42,"country":"Monaco","admin1":"Monaco"},
            {"name":"Nowhere","latitude":120.0,"longitude":7.0}
        ]}"#;
        let places = parse_places(json, ", ").unwrap();
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].region, "Riyadh Region, Saudi Arabia");
        assert_eq!(places[0].latitude, 24.69);
        assert_eq!(places[1].name, "Monaco");
        assert_eq!(places[1].region, "");
        assert_eq!(
            parse_places(r#"{"generationtime_ms":0.5}"#, ", "),
            Some(Vec::new())
        );
        assert_eq!(parse_places("nope", ", "), None);
    }

    #[test]
    fn degrees_round_and_convert() {
        assert_eq!(temperature(26.4, false), "26°C");
        assert_eq!(temperature(26.4, true), "80°F");
        assert_eq!(temperature(-0.4, false), "0°C");
        assert_eq!(temperature(-12.6, false), "-13°C");
        assert_eq!(short_temperature(26.5, false), "27°");
        assert!(Unit::Windows.fahrenheit(true));
        assert!(!Unit::Windows.fahrenheit(false));
        assert!(Unit::Fahrenheit.fahrenheit(false));
        assert!(!Unit::Celsius.fahrenheit(true));
    }

    #[test]
    fn every_wmo_code_has_one_of_twelve_conditions() {
        let codes = [
            0, 1, 2, 3, 45, 48, 51, 53, 55, 56, 57, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82,
            85, 86, 95, 96, 99,
        ];
        let mut seen: Vec<Condition> = codes.iter().map(|&c| Condition::from_wmo(c)).collect();
        seen.sort_by_key(|c| Condition::ALL.iter().position(|a| a == c));
        seen.dedup();
        assert_eq!(seen, Condition::ALL);
        assert_eq!(Condition::from_wmo(4), Condition::Cloudy);
        assert_eq!(Condition::Clear.words(true), "Sunny");
        assert_eq!(Condition::Clear.words(false), "Clear sky");
    }

    #[test]
    fn a_reading_ages_quietly() {
        assert_eq!(age(NOW, NOW + 10), Age::Fresh);
        assert_eq!(age(NOW, NOW + STALE as i64 + 1), Age::Stale);
        assert_eq!(age(NOW, NOW + USABLE as i64 + 1), Age::Gone);
        assert_eq!(age(NOW + 3600, NOW), Age::Gone);
        assert_eq!(until_refresh(NOW, NOW + 60), REFRESH - 60);
        assert_eq!(until_refresh(NOW, NOW + 4000), 0);
        // Read while the PC's clock was a day ahead: not shown, so not
        // waited for either.
        assert_eq!(until_refresh(NOW + 86_400, NOW), 0);
        assert_eq!(until_refresh(NOW + 60, NOW), REFRESH + 60);
    }

    /// The night the clocks go back has 25 hours, the one they go forward 23.
    #[test]
    fn the_first_day_is_today_when_the_clocks_change() {
        let mut f = parse_forecast(REAL_FORECAST, &riyadh(), 1_797_319_860).unwrap();
        for hours in [25, 23] {
            let first = f.days[0].time;
            for (i, day) in f.days.iter_mut().enumerate().skip(1) {
                day.time = first + hours * 3600 + (i as i64 - 1) * 86_400;
            }
            let next = f.days[1].time;
            assert_eq!(f.next_days(next - 60)[0].time, first);
            assert_eq!(f.next_days(next)[0].time, next);
        }
        let last = f.days.last().unwrap().time;
        assert_eq!(f.next_days(last + 86_399).len(), 1);
        assert!(f.next_days(last + 86_400).is_empty());
    }

    #[test]
    fn times_are_the_places_own() {
        // 1970-01-01 00:00 UTC was a Thursday; at +3 h, 03:00.
        assert_eq!(weekday(0, 0), 3);
        assert_eq!(local_time(0, 10_800), (3, 0));
        assert_eq!(local_time(-60, 0), (23, 59));
        assert_eq!(weekday(-60, 0), 2);
    }

    #[test]
    fn settings_keep_to_their_ranges_and_a_rough_place() {
        let w = Weather {
            size: 250,
            words_size: 1,
            place: Some(riyadh()),
            ..Weather::default()
        }
        .clamped();
        assert_eq!(w.size, 130);
        assert_eq!(w.words_size, 70);
        assert_eq!(w.place.as_ref().map(|p| p.longitude), Some(46.72));
        let far = Weather {
            place: Some(Place {
                latitude: f64::NAN,
                ..riyadh()
            }),
            ..Weather::default()
        };
        assert_eq!(far.clamped().place, None);
        assert!(!Weather::default().on);
        let back: Weather = serde_json::from_str(r#"{"on":true}"#).unwrap();
        assert!(back.on);
        assert_eq!(back.style, Style::Full);
    }
}
