//! The calendar piece's source: a calendar file on this PC, or a link to
//! one (the "secret address in iCal format" every calendar service gives).
//! It is read when the panel shows it and kept for half an hour; with the
//! panel closed nothing is read. The link is asked for the calendar and
//! nothing is sent to it but that request.

use super::ics::{self, Event};
use crate::lock_ext::LockSafe;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// What a source is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    None,
    File(String),
    Link(String),
}

/// Reads what the user typed or picked: a link (`https://`, or `webcal://`
/// which is the same thing) or a file's path. Plain `http://` is not
/// taken: a calendar is private.
pub fn source(text: &str) -> Source {
    let text = text.trim().trim_matches('"');
    if text.is_empty() {
        return Source::None;
    }
    let lower = text.to_ascii_lowercase();
    if let Some(rest) = lower
        .starts_with("webcal://")
        .then(|| &text["webcal://".len()..])
    {
        return Source::Link(format!("https://{rest}"));
    }
    if lower.starts_with("https://") {
        return Source::Link(text.to_owned());
    }
    if lower.starts_with("http://") {
        return Source::None;
    }
    Source::File(text.to_owned())
}

/// Where the piece stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    /// No calendar chosen.
    #[default]
    Unset,
    Reading,
    /// What comes next, soonest first.
    Ready(Vec<Event>),
    /// The file or link couldn't be read.
    Failed,
}

struct Kept {
    of: String,
    text: Option<String>,
    read_at: Option<Instant>,
    reading: bool,
    failed: bool,
    /// What comes next as worked out last, for how many events and in which
    /// minute: the panel asks every second, and a calendar of years takes
    /// its time.
    next: Option<(i64, usize, Vec<Event>)>,
}

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    of: String::new(),
    text: None,
    read_at: None,
    reading: false,
    failed: false,
    next: None,
});

const FRESH_FOR: Duration = Duration::from_secs(1800);
const RETRY_AFTER: Duration = Duration::from_secs(120);

fn load(source: &Source) -> Option<String> {
    match source {
        Source::None => None,
        Source::File(path) => {
            let size = std::fs::metadata(path).ok()?.len();
            (size <= ics::LARGEST as u64)
                .then(|| std::fs::read(path).ok())
                .flatten()
                .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        }
        Source::Link(url) => {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(8)))
                .timeout_per_read(Some(Duration::from_secs(12)))
                .user_agent("VANTA")
                // Not in the clear after a redirect either.
                .https_only(true)
                .build()
                .new_agent();
            agent
                .get(url)
                .call()
                .ok()?
                .body_mut()
                .with_config()
                .limit(ics::LARGEST as u64)
                .read_to_string()
                .ok()
        }
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn local_offset() -> i64 {
    use chrono::Offset;
    i64::from(chrono::Local::now().offset().fix().local_minus_utc())
}

/// How far the clock of `zone` (this PC's: none, or one Windows does not
/// know) is from UTC when it reads `at`, seconds.
fn offset_at(zone: Option<&str>, at: i64) -> i64 {
    use chrono::{Offset, TimeZone};
    if let Some(offset) = zone.and_then(|z| super::world::offset(z, at)) {
        return offset;
    }
    chrono::DateTime::from_timestamp(at, 0)
        .and_then(|t| {
            chrono::Local
                .offset_from_local_datetime(&t.naive_utc())
                .earliest()
        })
        .map_or_else(local_offset, |o| i64::from(o.fix().local_minus_utc()))
}

/// What comes next in the chosen calendar. Reads it (on a thread) when it
/// was never read, is stale, or another was chosen; `then` is called when
/// the read is done.
pub fn coming(chosen: &str, most: usize, then: impl FnOnce() + Send + 'static) -> State {
    let from = source(chosen);
    if from == Source::None {
        return State::Unset;
    }
    let mut kept = KEPT.lock_safe();
    if kept.of != chosen {
        kept.of = chosen.to_owned();
        kept.text = None;
        kept.read_at = None;
        kept.failed = false;
        kept.next = None;
    }
    let wait = if kept.failed { RETRY_AFTER } else { FRESH_FOR };
    let stale = kept.read_at.is_none_or(|at| at.elapsed() > wait);
    if stale && !kept.reading {
        kept.reading = true;
        let of = chosen.to_owned();
        let started = std::thread::Builder::new()
            .name("calendar".into())
            .spawn(move || {
                let text = load(&from);
                let mut kept = KEPT.lock_safe();
                kept.reading = false;
                // Another was chosen meanwhile: this answer is of no use.
                if kept.of == of {
                    kept.failed = text.is_none();
                    if text.is_some() {
                        kept.text = text;
                        kept.next = None;
                    }
                    kept.read_at = Some(Instant::now());
                }
                drop(kept);
                then();
            });
        if started.is_err() {
            kept.reading = false;
        }
    }
    let now = unix_now();
    if let Some((minute, count, events)) = &kept.next {
        if (*minute, *count) == (now / 60, most) {
            return State::Ready(events.clone());
        }
    }
    let next = kept
        .text
        .as_ref()
        .map(|text| ics::coming(text, now, &offset_at, most));
    kept.next = next.clone().map(|events| (now / 60, most, events));
    match next {
        Some(events) => State::Ready(events),
        None if kept.failed => State::Failed,
        None => State::Reading,
    }
}

/// Forgets what was read (the piece was turned off).
pub fn forget() {
    let mut kept = KEPT.lock_safe();
    kept.of.clear();
    kept.text = None;
    kept.read_at = None;
    kept.failed = false;
    kept.next = None;
}

/// When an event is, against now: (days from today, minutes of its day),
/// by this PC's clock.
pub fn day_and_minute(start: i64, now: i64, offset: i64) -> (i64, i64) {
    let local = start + offset;
    let today = (now + offset).div_euclid(86_400);
    (
        local.div_euclid(86_400) - today,
        local.rem_euclid(86_400) / 60,
    )
}

/// [`day_and_minute`] for now, here.
pub fn when(event: &Event) -> (i64, i64) {
    day_and_minute(event.start, unix_now(), local_offset())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_is_a_private_link_or_a_file() {
        assert_eq!(source("  "), Source::None);
        assert_eq!(
            source("webcal://example.com/a.ics"),
            Source::Link("https://example.com/a.ics".into())
        );
        assert_eq!(
            source("HTTPS://example.com/a.ics"),
            Source::Link("HTTPS://example.com/a.ics".into())
        );
        // A calendar is never asked for in the clear.
        assert_eq!(source("http://example.com/a.ics"), Source::None);
        assert_eq!(
            source(r#""C:\Users\me\cal.ics""#),
            Source::File(r"C:\Users\me\cal.ics".into())
        );
    }

    #[test]
    fn a_file_is_read_and_a_missing_one_fails() {
        let path = std::env::temp_dir().join(format!("vanta-cal-test-{}.ics", std::process::id()));
        std::fs::write(
            &path,
            "BEGIN:VEVENT\nDTSTART:20990101T100000Z\nSUMMARY:Far\nEND:VEVENT\n",
        )
        .unwrap();
        let text = load(&Source::File(path.display().to_string())).unwrap();
        assert_eq!(ics::coming(&text, 0, &|_, _| 0, 5)[0].title, "Far");
        let _ = std::fs::remove_file(&path);
        assert!(load(&Source::File(path.display().to_string())).is_none());
        assert!(load(&Source::None).is_none());
    }

    #[test]
    fn an_event_is_placed_against_today() {
        let day = 86_400;
        // Now: day 100, 22:00 UTC, on a clock 3 hours ahead (01:00 of day 101).
        let now = 100 * day + 22 * 3600;
        let off = 3 * 3600;
        // 23:30 UTC the same day is 02:30 today here.
        assert_eq!(
            day_and_minute(100 * day + 23 * 3600 + 1800, now, off),
            (0, 150)
        );
        assert_eq!(day_and_minute(101 * day + 22 * 3600, now, off), (1, 60));
        assert_eq!(day_and_minute(100 * day, now, off), (-1, 180));
    }
}
