//! The weather beside VANTA's taskbar clock: the temperature and the sky
//! for a city the user picked by searching for it (nothing is located on
//! its own). Read from Open-Meteo every twenty minutes while it shows, and
//! the last reading is kept on disk for when there is no internet.
//!
//! Weather data by Open-Meteo.com (CC BY 4.0); places from GeoNames. The
//! pictures are Meteocons by Bas Milius (MIT).

use crate::clock_face::{Face, Setting, Type, HEIGHT};
use crate::iconify::Failed;
use crate::lock_ext::LockSafe;
use serde::{Deserialize, Serialize};
use std::sync::mpsc::{self, Sender};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How the weather shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Style {
    /// Not shown.
    #[default]
    Hidden,
    /// A picture, a large temperature and the sky in words under it.
    Full,
    /// A picture and the temperature.
    Compact,
    /// The temperature and the words, no picture.
    Text,
}

/// A place found by searching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct City {
    pub name: String,
    /// Its region and country, to tell it from others of the same name.
    #[serde(default)]
    pub region: String,
    pub latitude: f64,
    pub longitude: f64,
}

/// What is chosen, kept in VANTA's data folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Saved {
    pub style: Style,
    pub city: Option<City>,
    pub fahrenheit: bool,
}

/// One reading of the sky.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// When it was read, seconds since 1970.
    pub at: u64,
    pub celsius: f32,
    /// The WMO weather code.
    pub code: u32,
    pub day: bool,
    /// The place it is for.
    pub latitude: f64,
    pub longitude: f64,
}

/// A reading is asked for again after this long.
const FRESH: Duration = Duration::from_secs(20 * 60);
/// With no internet the last reading still shows for this long.
const USABLE: Duration = Duration::from_secs(3 * 3600);
/// After a failure the next try waits this long.
const RETRY: Duration = Duration::from_secs(120);

fn dir() -> Option<std::path::PathBuf> {
    crate::windows::aesthetics_page::data_dir()
}

fn read<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    let bytes = std::fs::read(dir()?.join(name)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn write<T: Serialize>(name: &str, value: &T) {
    let Some(dir) = dir() else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(bytes) = serde_json::to_vec_pretty(value) {
        let _ = std::fs::write(dir.join(name), bytes);
    }
}

static NOW: Mutex<Option<Saved>> = Mutex::new(None);
static LAST: Mutex<Option<Option<Reading>>> = Mutex::new(None);
static WAKE: Mutex<Option<Sender<()>>> = Mutex::new(None);

/// What is chosen now.
pub fn current() -> Saved {
    NOW.lock_safe()
        .get_or_insert_with(|| read("weather.json").unwrap_or_default())
        .clone()
}

/// Saves the choice; the taskbar follows at once.
pub fn set(saved: &Saved) {
    write("weather.json", saved);
    *NOW.lock_safe() = Some(saved.clone());
    start();
    if let Some(wake) = WAKE.lock_safe().as_ref() {
        let _ = wake.send(());
    }
    crate::taskbar_clock::nudge();
}

/// No weather on the taskbar ("Reset everything"); the city stays chosen.
pub fn reset() {
    let saved = current();
    if saved.style != Style::Hidden {
        set(&Saved {
            style: Style::Hidden,
            ..saved
        });
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn last() -> Option<Reading> {
    *LAST
        .lock_safe()
        .get_or_insert_with(|| read("weather-reading.json"))
}

/// Whether `r` is for `city` and no older than `within`.
fn serves(r: &Reading, city: &City, within: Duration, now: u64) -> bool {
    (r.latitude - city.latitude).abs() < 0.02
        && (r.longitude - city.longitude).abs() < 0.02
        && now.saturating_sub(r.at) <= within.as_secs()
}

/// The reading to show for the chosen city, when there is one recent
/// enough.
pub fn reading() -> Option<Reading> {
    let city = current().city?;
    last().filter(|r| serves(r, &city, USABLE, unix_now()))
}

/// On VANTA's start and whenever the weather is turned on: the thread that
/// keeps the reading fresh, once.
pub fn start() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if current().style == Style::Hidden {
        return;
    }
    STARTED.call_once(|| {
        let (tx, rx) = mpsc::channel();
        *WAKE.lock_safe() = Some(tx);
        let _ = std::thread::Builder::new()
            .name("weather".into())
            .spawn(move || {
                let mut failed_at: Option<std::time::Instant> = None;
                loop {
                    let saved = current();
                    let showing =
                        saved.style != Style::Hidden && crate::taskbar_clock::current().on;
                    if let (true, Some(city)) = (showing, &saved.city) {
                        let fresh = last().is_some_and(|r| serves(&r, city, FRESH, unix_now()));
                        let may_try = failed_at.is_none_or(|t| t.elapsed() >= RETRY);
                        if !fresh && may_try {
                            match fetch(city) {
                                Ok(r) => {
                                    failed_at = None;
                                    write("weather-reading.json", &r);
                                    *LAST.lock_safe() = Some(Some(r));
                                    crate::taskbar_clock::nudge();
                                }
                                Err(_) => failed_at = Some(std::time::Instant::now()),
                            }
                        }
                    }
                    // A change of city or style wakes it; otherwise a look
                    // a minute.
                    if rx.recv_timeout(Duration::from_secs(60)).is_ok() {
                        failed_at = None;
                        while rx.try_recv().is_ok() {}
                    }
                }
            });
    });
}

/// The address that answers with the sky over `city` now.
pub fn reading_url(city: &City) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={:.2}&longitude={:.2}&current=temperature_2m,weather_code,is_day",
        city.latitude, city.longitude
    )
}

/// The reading out of Open-Meteo's answer.
pub fn parse_reading(json: &str, city: &City, at: u64) -> Option<Reading> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let c = v.get("current")?;
    Some(Reading {
        at,
        celsius: c.get("temperature_2m")?.as_f64()? as f32,
        code: c.get("weather_code")?.as_u64()? as u32,
        day: c.get("is_day").and_then(serde_json::Value::as_u64) != Some(0),
        latitude: city.latitude,
        longitude: city.longitude,
    })
}

fn fetch(city: &City) -> Result<Reading, Failed> {
    let text = crate::iconify::fetch(&reading_url(city))?;
    parse_reading(&text, city, unix_now()).ok_or(Failed::Unreadable)
}

/// The address that answers with the places called `query`.
pub fn search_url(query: &str, arabic: bool) -> String {
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=8&language={}&format=json",
        crate::iconify::encode(query.trim()),
        if arabic { "ar" } else { "en" }
    )
}

/// The places out of the search's answer (none found is an empty list).
pub fn parse_places(json: &str) -> Option<Vec<City>> {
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
                let region: Vec<String> = [text(r, "admin1"), text(r, "country")]
                    .into_iter()
                    .flatten()
                    .filter(|part| *part != name)
                    .collect();
                Some(City {
                    name,
                    region: region.join(if crate::i18n::is_arabic() {
                        "، "
                    } else {
                        ", "
                    }),
                    latitude: r.get("latitude")?.as_f64()?,
                    longitude: r.get("longitude")?.as_f64()?,
                })
            })
            .collect(),
    )
}

/// The places called `query`. Slow: call it off the UI thread.
pub fn search(query: &str, arabic: bool) -> Result<Vec<City>, Failed> {
    let text = crate::iconify::fetch(&search_url(query, arabic))?;
    parse_places(&text).ok_or(Failed::Unreadable)
}

/// The sky in a word or two (English; the translation table has the
/// Arabic), for a WMO code.
pub fn words(code: u32, day: bool) -> &'static str {
    match code {
        0 if day => "Sunny",
        0 => "Clear sky",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Cloudy",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 | 63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 | 73 | 77 => "Snow",
        75 => "Heavy snow",
        80 | 81 => "Showers",
        82 => "Heavy showers",
        85 | 86 => "Snow showers",
        95 | 97 => "Thunderstorm",
        96 | 99 => "Thunderstorm, hail",
        _ => "Cloudy",
    }
}

/// The picture for a WMO code (Meteocons, MIT), as SVG.
fn picture(code: u32, day: bool) -> &'static str {
    match code {
        0 | 1 if day => include_str!("../assets/weather/clear-day.svg"),
        0 | 1 => include_str!("../assets/weather/clear-night.svg"),
        2 if day => include_str!("../assets/weather/partly-cloudy-day.svg"),
        2 => include_str!("../assets/weather/partly-cloudy-night.svg"),
        3 => include_str!("../assets/weather/overcast.svg"),
        45 | 48 => include_str!("../assets/weather/fog.svg"),
        51 | 53 | 55 => include_str!("../assets/weather/drizzle.svg"),
        56 | 57 | 66 | 67 => include_str!("../assets/weather/sleet.svg"),
        61 | 63 | 65 | 80..=82 => include_str!("../assets/weather/rain.svg"),
        71 | 73 | 75 | 77 | 85 | 86 => include_str!("../assets/weather/snow.svg"),
        95..=99 => include_str!("../assets/weather/thunderstorms.svg"),
        _ => include_str!("../assets/weather/cloudy.svg"),
    }
}

/// `svg` (a whole picture) placed in a `size` square whose corner is at
/// `x`, `y`, inside another drawing.
fn placed(svg: &str, x: f32, y: f32, size: f32) -> String {
    // The picture's own opening tag gives way to one that says where it
    // goes; its drawing space stays.
    let Some(end) = svg.find('>') else {
        return String::new();
    };
    let view = svg[..end]
        .split("viewBox=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .unwrap_or("0 0 512 512");
    format!(
        "<svg x=\"{x:.2}\" y=\"{y:.2}\" width=\"{size:.2}\" height=\"{size:.2}\" viewBox=\"{view}\">{}",
        &svg[end + 1..]
    )
}

/// The temperature as it is written: "24°".
pub fn degrees(celsius: f32, fahrenheit: bool) -> String {
    let value = if fahrenheit {
        celsius * 9.0 / 5.0 + 32.0
    } else {
        celsius
    };
    // No "-0".
    format!("{}°", value.round() as i32)
}

/// The weather's drawing, to stand beside the clock's: `k` is the clock's
/// size and `ink` its colour for words. `None` when it is hidden.
pub fn face(
    style: Style,
    fahrenheit: bool,
    r: &Reading,
    s: &Setting,
    k: f32,
    ink: [u8; 3],
) -> Option<Face> {
    if style == Style::Hidden {
        return None;
    }
    let k = k.clamp(0.8, 1.3);
    let fill = format!("#{:02x}{:02x}{:02x}", ink[0], ink[1], ink[2]);
    let temp = degrees(r.celsius, fahrenheit);
    let words = crate::i18n::tr(words(r.code, r.day)).to_owned();
    let with_picture = style != Style::Text;
    let with_words = style != Style::Compact;
    let tt = Type {
        size: if with_words { 20.0 } else { 17.0 } * k,
        weight: 700,
    };
    let wt = Type {
        size: 11.0 * k,
        weight: 500,
    };
    let pad = 8.0;
    // The pictures have air around them: the square is drawn larger than
    // the room it is given.
    let (room, square) = if with_picture {
        (30.0 * k, 44.0 * k)
    } else {
        (0.0, 0.0)
    };
    let gap = if with_picture { 6.0 * k } else { 0.0 };
    let temp_w = (s.measure)(&temp, tt);
    let words_w = if with_words {
        (s.measure)(&words, wt)
    } else {
        0.0
    };
    let text_w = temp_w.max(words_w);
    let width = (pad * 2.0 + room + gap + text_w).ceil();
    // Reading order: the picture leads, on the right in Arabic.
    let (picture_x, text_x) = if s.arabic {
        (width - pad - room, pad)
    } else {
        (pad, pad + room + gap)
    };
    let mut body = String::new();
    if with_picture {
        body.push_str(&placed(
            picture(r.code, r.day),
            picture_x - (square - room) / 2.0,
            (HEIGHT - square) / 2.0,
            square,
        ));
    }
    let mut text = |x: f32, y: f32, what: &str, t: Type, opacity: f32| {
        body.push_str(&format!(
            "<text x=\"{x:.2}\" y=\"{y:.2}\" font-family=\"{}\" font-size=\"{}\" font-weight=\"{}\" fill=\"{fill}\" fill-opacity=\"{opacity}\">{}</text>",
            s.families,
            t.size,
            t.weight,
            what.replace('&', "&amp;").replace('<', "&lt;")
        ));
    };
    // Each line hugs the picture's side.
    let line_x = |w: f32| {
        if s.arabic {
            text_x + text_w - w
        } else {
            text_x
        }
    };
    if with_words {
        text(
            line_x(temp_w),
            HEIGHT / 2.0 + tt.size * 0.36 - 7.0 * k,
            &temp,
            tt,
            1.0,
        );
        text(line_x(words_w), HEIGHT / 2.0 + 15.5 * k, &words, wt, 0.72);
    } else {
        text(
            line_x(temp_w),
            HEIGHT / 2.0 + tt.size * 0.36,
            &temp,
            tt,
            1.0,
        );
    }
    Some(Face {
        width,
        height: HEIGHT,
        body,
    })
}

/// The clock's drawing and the weather's as one: the clock keeps the
/// taskbar's corner (`at_left`: the left one) and the weather stands on its
/// inner side.
pub fn beside(clock: Face, weather: Face, at_left: bool) -> Face {
    let (clock_x, weather_x) = if at_left {
        (0.0, clock.width)
    } else {
        (weather.width, 0.0)
    };
    Face {
        width: clock.width + weather.width,
        height: clock.height,
        body: format!(
            "<g transform=\"translate({clock_x} 0)\">{}</g><g transform=\"translate({weather_x} 0)\">{}</g>",
            clock.body, weather.body
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn city() -> City {
        City {
            name: "Riyadh".into(),
            region: "Riyadh Region, Saudi Arabia".into(),
            latitude: 24.68773,
            longitude: 46.72185,
        }
    }

    #[test]
    fn a_reading_comes_out_of_the_answer() {
        let json = r#"{"latitude":24.71,"current_units":{"temperature_2m":"°C"},"current":{"time":"2026-12-04T23:30","interval":900,"temperature_2m":16.2,"weather_code":1,"is_day":0}}"#;
        let r = parse_reading(json, &city(), 100).expect("a reading");
        assert_eq!((r.code, r.day, r.at), (1, false, 100));
        assert!((r.celsius - 16.2).abs() < 0.01);
        assert!(parse_reading(r#"{"error":true,"reason":"x"}"#, &city(), 1).is_none());
    }

    #[test]
    fn places_come_out_of_a_search_and_none_is_an_empty_list() {
        let json = r#"{"results":[{"id":1,"name":"Riyadh","latitude":24.68,"longitude":46.72,"country":"Saudi Arabia","admin1":"Riyadh Region"},{"name":"Berlin","latitude":52.5,"longitude":13.4,"country":"Germany","admin1":"Berlin"}]}"#;
        let places = parse_places(json).expect("places");
        assert_eq!(places.len(), 2);
        assert_eq!(places[0].name, "Riyadh");
        assert!(places[0].region.contains("Saudi Arabia"));
        // A region named like the city isn't said twice.
        assert_eq!(places[1].region, "Germany");
        assert_eq!(parse_places(r#"{"generationtime_ms":0.1}"#), Some(vec![]));
        assert_eq!(parse_places("not json"), None);
    }

    #[test]
    fn the_addresses_carry_only_the_place() {
        let url = reading_url(&city());
        assert!(url.contains("latitude=24.69&longitude=46.72"), "{url}");
        assert!(search_url(" New York ", false).contains("name=New%20York&"));
        assert!(search_url("x", true).contains("language=ar"));
    }

    #[test]
    fn a_reading_serves_its_own_city_while_it_is_recent() {
        let r = Reading {
            at: 1000,
            celsius: 20.0,
            code: 0,
            day: true,
            latitude: 24.68773,
            longitude: 46.72185,
        };
        assert!(serves(&r, &city(), FRESH, 1000 + 60));
        assert!(!serves(&r, &city(), FRESH, 1000 + 21 * 60));
        assert!(serves(&r, &city(), USABLE, 1000 + 21 * 60));
        let other = City {
            latitude: 52.5,
            longitude: 13.4,
            ..city()
        };
        assert!(!serves(&r, &other, FRESH, 1000));
    }

    #[test]
    fn degrees_are_whole_and_turn_into_fahrenheit() {
        assert_eq!(degrees(16.2, false), "16°");
        assert_eq!(degrees(20.0, true), "68°");
        assert_eq!(degrees(-0.2, false), "0°");
    }

    #[test]
    fn every_style_draws_what_it_names() {
        let measure = |text: &str, t: Type| text.chars().count() as f32 * t.size * 0.55;
        let s = Setting {
            arabic: false,
            at_left: false,
            light_taskbar: false,
            families: "Segoe UI",
            measure: &measure,
        };
        let r = Reading {
            at: 0,
            celsius: 24.0,
            code: 2,
            day: true,
            latitude: 0.0,
            longitude: 0.0,
        };
        let draw = |style| face(style, false, &r, &s, 1.0, [255, 255, 255]);
        assert!(draw(Style::Hidden).is_none());
        let full = draw(Style::Full).expect("full");
        assert!(full.body.contains("<svg") && full.body.contains("Partly cloudy"));
        let compact = draw(Style::Compact).expect("compact");
        assert!(compact.body.contains("<svg") && !compact.body.contains("Partly cloudy"));
        let text = draw(Style::Text).expect("text");
        assert!(!text.body.contains("<svg") && text.body.contains("24°"));
        assert!(compact.width < full.width);
        let both = beside(full.clone(), compact.clone(), true);
        assert_eq!(both.width, full.width + compact.width);
    }
}
