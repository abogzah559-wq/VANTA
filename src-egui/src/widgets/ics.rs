//! Reads a calendar file (`.ics`, the format every calendar exports and
//! publishes) and says what comes next. Only what the panel shows is read:
//! each event's start, end, title and place, and the plain ways an event
//! repeats (every so many days, weeks, months or years, until a date or a
//! number of times).
//!
//! Times are kept as seconds since 1970 in UTC. A time written with a `Z`
//! is UTC already; any other is taken as this PC's own clock (the caller
//! says how far that is from UTC).

/// One event, once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub title: String,
    pub place: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Repeat {
    every: Every,
    interval: u32,
    until: Option<i64>,
    count: Option<u32>,
}

/// Days since 1970 for a calendar date (any date, proleptic Gregorian).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar date of a day counted from 1970.
pub fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn number(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// A date or date-time as calendars write it (`20260314` or
/// `20260314T093000` with an optional `Z`): seconds since 1970 in UTC, and
/// whether it is a whole day.
fn when(value: &str, local_offset: i64) -> Option<(i64, bool)> {
    let value = value.trim();
    let (date, time) = value
        .split_once('T')
        .map_or((value, None), |(d, t)| (d, Some(t)));
    if date.len() != 8 {
        return None;
    }
    let (y, m, d) = (
        number(date.get(0..4)?)?,
        number(date.get(4..6)?)?,
        number(date.get(6..8)?)?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    let day = days_from_civil(y, m, d) * 86_400;
    let Some(time) = time else {
        // A whole day is this PC's day.
        return Some((day - local_offset, true));
    };
    let (time, utc) = time.strip_suffix('Z').map_or((time, false), |t| (t, true));
    if time.len() != 6 {
        return None;
    }
    let (h, mi, s) = (
        number(time.get(0..2)?)?,
        number(time.get(2..4)?)?,
        number(time.get(4..6)?)?,
    );
    if h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let at = day + h * 3600 + mi * 60 + s;
    Some((if utc { at } else { at - local_offset }, false))
}

/// Text as calendars write it, read back: `\n`, `\,`, `\;`, `\\`.
fn plain(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n' | 'N') => out.push(' '),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out.trim().chars().take(120).collect()
}

fn repeat(value: &str, local_offset: i64) -> Option<Repeat> {
    let mut rule = Repeat {
        every: Every::Day,
        interval: 1,
        until: None,
        count: None,
    };
    let mut known = false;
    for part in value.split(';') {
        let (key, v) = part.split_once('=')?;
        match key.trim().to_ascii_uppercase().as_str() {
            "FREQ" => {
                rule.every = match v.trim().to_ascii_uppercase().as_str() {
                    "DAILY" => Every::Day,
                    "WEEKLY" => Every::Week,
                    "MONTHLY" => Every::Month,
                    "YEARLY" => Every::Year,
                    _ => return None,
                };
                known = true;
            }
            "INTERVAL" => rule.interval = v.trim().parse().ok().filter(|n| *n >= 1)?,
            "UNTIL" => rule.until = when(v, local_offset).map(|(at, _)| at),
            "COUNT" => rule.count = v.trim().parse().ok(),
            // On which weekdays, which day of the month: such an event is
            // shown once, at its first time, sooner than at wrong times.
            "BYDAY" | "BYMONTHDAY" | "BYMONTH" | "BYSETPOS" | "BYYEARDAY" | "BYWEEKNO"
                if v.contains(',') || key.trim().eq_ignore_ascii_case("BYSETPOS") =>
            {
                return None;
            }
            _ => {}
        }
    }
    known.then_some(rule)
}

/// The `n`th time an event that starts at `start` (local seconds) repeats.
fn nth(start_local: i64, rule: Repeat, n: i64) -> Option<i64> {
    let step = n.checked_mul(i64::from(rule.interval))?;
    match rule.every {
        Every::Day => start_local.checked_add(step.checked_mul(86_400)?),
        Every::Week => start_local.checked_add(step.checked_mul(7 * 86_400)?),
        Every::Month | Every::Year => {
            let day = start_local.div_euclid(86_400);
            let (y, m, d) = civil_from_days(day);
            let months = if rule.every == Every::Year {
                step.checked_mul(12)?
            } else {
                step
            };
            let total = (y * 12 + (m - 1)).checked_add(months)?;
            let (ny, nm) = (total.div_euclid(12), total.rem_euclid(12) + 1);
            // A day the month doesn't have (the 31st, 29 February) is no
            // time of this event.
            let back = civil_from_days(days_from_civil(ny, nm, d));
            (back == (ny, nm, d))
                .then(|| days_from_civil(ny, nm, d) * 86_400 + start_local.rem_euclid(86_400))
        }
    }
}

/// How many repeats are looked through for the next one, at most.
const LOOKED: i64 = 4000;

/// The first time the event is still to come (ends after `now`).
fn next_time(event: &Event, rule: Option<Repeat>, now: i64, local_offset: i64) -> Option<Event> {
    let length = event.end - event.start;
    let Some(rule) = rule else {
        return (event.end > now).then(|| event.clone());
    };
    let start_local = event.start + local_offset;
    // Straight to the neighbourhood of now, for events that began long ago.
    let unit = match rule.every {
        Every::Day => 86_400,
        Every::Week => 7 * 86_400,
        Every::Month => 28 * 86_400,
        Every::Year => 365 * 86_400,
    } * i64::from(rule.interval);
    let first = ((now - event.start) / unit - 2).max(0);
    for n in first..first + LOOKED {
        if rule.count.is_some_and(|c| n >= i64::from(c)) {
            return None;
        }
        let Some(local) = nth(start_local, rule, n) else {
            continue;
        };
        let start = local - local_offset;
        if rule.until.is_some_and(|u| start > u) {
            return None;
        }
        if start + length > now {
            return Some(Event {
                start,
                end: start + length,
                ..event.clone()
            });
        }
    }
    None
}

/// The largest calendar read: a published calendar of years is a few
/// megabytes.
pub const LARGEST: usize = 8 * 1024 * 1024;

/// The events of a calendar's text that are still to come at `now`, soonest
/// first, at most `most` of them. `local_offset` is this PC's clock against
/// UTC in seconds.
pub fn coming(text: &str, now: i64, local_offset: i64, most: usize) -> Vec<Event> {
    if text.len() > LARGEST {
        return Vec::new();
    }
    // Long lines are folded: a line that begins with a space goes on from
    // the one before.
    let mut lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        match raw.strip_prefix([' ', '\t']) {
            Some(more) if !lines.is_empty() => {
                if let Some(last) = lines.last_mut() {
                    last.push_str(more);
                }
            }
            _ => lines.push(raw.trim_end().to_owned()),
        }
    }
    let mut out: Vec<Event> = Vec::new();
    let mut open: Option<(Event, Option<Repeat>, bool, bool)> = None;
    for line in &lines {
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            open = Some((
                Event {
                    start: 0,
                    end: 0,
                    all_day: false,
                    title: String::new(),
                    place: String::new(),
                },
                None,
                false,
                false,
            ));
            continue;
        }
        if line.eq_ignore_ascii_case("END:VEVENT") {
            if let Some((mut event, rule, started, ended)) = open.take() {
                if started {
                    if !ended || event.end < event.start {
                        event.end = event.start + if event.all_day { 86_400 } else { 0 };
                    }
                    if let Some(next) = next_time(&event, rule, now, local_offset) {
                        out.push(next);
                    }
                }
            }
            continue;
        }
        let Some((event, rule, started, ended)) = open.as_mut() else {
            continue;
        };
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        // "DTSTART;TZID=Europe/Paris" — what follows the name's `;` says
        // how the value is written, which its own shape says too.
        let key = name.split(';').next().unwrap_or(name).to_ascii_uppercase();
        match key.as_str() {
            "DTSTART" => {
                if let Some((at, day)) = when(value, local_offset) {
                    event.start = at;
                    event.all_day = day;
                    *started = true;
                }
            }
            "DTEND" => {
                if let Some((at, _)) = when(value, local_offset) {
                    event.end = at;
                    *ended = true;
                }
            }
            "SUMMARY" => event.title = plain(value),
            "LOCATION" => event.place = plain(value),
            "RRULE" => *rule = repeat(value, local_offset),
            "STATUS" if value.trim().eq_ignore_ascii_case("CANCELLED") => *started = false,
            _ => {}
        }
    }
    out.sort_by_key(|e| e.start);
    out.truncate(most);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, m: i64, d: i64, h: i64, mi: i64) -> i64 {
        days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60
    }

    const CAL: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART:20260310T090000Z\r\nDTEND:20260310T100000Z\r\nSUMMARY:Stand-up\\, team\r\nLOCATION:Room 2\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20260312\r\nSUMMARY:A very long title that is fol\r\n ded over two lines\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20200101T120000Z\r\nDTEND:20200101T123000Z\r\nRRULE:FREQ=WEEKLY;INTERVAL=2\r\nSUMMARY:Every other week\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20260311T080000Z\r\nSTATUS:CANCELLED\r\nSUMMARY:Off\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn dates_go_round() {
        for day in [-800_000, -1, 0, 1, 59, 60, 11_016, 20_000, 500_000] {
            let (y, m, d) = civil_from_days(day);
            assert_eq!(days_from_civil(y, m, d), day);
        }
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
    }

    #[test]
    fn what_comes_next_is_found_in_order() {
        let now = at(2026, 3, 10, 9, 30);
        let got = coming(CAL, now, 0, 10);
        let titles: Vec<&str> = got.iter().map(|e| e.title.as_str()).collect();
        // The stand-up is still going; the cancelled one is not shown.
        assert_eq!(
            titles,
            [
                "Stand-up, team",
                "A very long title that is folded over two lines",
                "Every other week"
            ]
        );
        assert_eq!(got[0].place, "Room 2");
        assert!(got[1].all_day && got[1].end - got[1].start == 86_400);
        // Every other Wednesday from 1 January 2020: the next after 10
        // March 2026 is the 18th.
        assert_eq!(got[2].start, at(2026, 3, 18, 12, 0));
        // An hour later the stand-up is over.
        assert_eq!(coming(CAL, now + 3600, 0, 10).len(), 2);
        assert_eq!(coming(CAL, now, 0, 1).len(), 1);
    }

    #[test]
    fn local_times_follow_this_pcs_clock() {
        let cal = "BEGIN:VEVENT\nDTSTART;TZID=Asia/Riyadh:20260310T090000\nSUMMARY:x\nEND:VEVENT\n";
        // Nine in the morning at UTC+3 is six in UTC.
        assert_eq!(coming(cal, 0, 3 * 3600, 1)[0].start, at(2026, 3, 10, 6, 0));
    }

    #[test]
    fn repeats_end_and_skip_days_that_dont_exist() {
        let monthly =
            "BEGIN:VEVENT\nDTSTART:20260131T100000Z\nRRULE:FREQ=MONTHLY\nSUMMARY:m\nEND:VEVENT\n";
        // After 31 January the next 31st is in March.
        assert_eq!(
            coming(monthly, at(2026, 2, 1, 0, 0), 0, 1)[0].start,
            at(2026, 3, 31, 10, 0)
        );
        let counted = "BEGIN:VEVENT\nDTSTART:20260101T100000Z\nRRULE:FREQ=DAILY;COUNT=3\nSUMMARY:c\nEND:VEVENT\n";
        assert_eq!(
            coming(counted, at(2026, 1, 2, 11, 0), 0, 1)[0].start,
            at(2026, 1, 3, 10, 0)
        );
        assert!(coming(counted, at(2026, 1, 4, 0, 0), 0, 1).is_empty());
        let until = "BEGIN:VEVENT\nDTSTART:20260101T100000Z\nRRULE:FREQ=YEARLY;UNTIL=20270601T000000Z\nSUMMARY:u\nEND:VEVENT\n";
        assert_eq!(
            coming(until, at(2026, 6, 1, 0, 0), 0, 1)[0].start,
            at(2027, 1, 1, 10, 0)
        );
        assert!(coming(until, at(2027, 6, 1, 0, 0), 0, 1).is_empty());
    }

    proptest::proptest! {
        /// Any text at all: no panic, and nothing shown is already over.
        #[test]
        fn any_text_is_read_safely(body in "[A-Z:;=0-9TZ\\r\\n ,\\\\a-z-]{0,400}", now in 0i64..4_000_000_000, off in -50_400i64..50_400) {
            let text = format!("BEGIN:VEVENT\n{body}\nEND:VEVENT\nBEGIN:VEVENT\nDTSTART:20260101T100000Z\nRRULE:{body}\nEND:VEVENT\n");
            for e in coming(&text, now, off, 50) {
                proptest::prop_assert!(e.end >= e.start);
                proptest::prop_assert!(e.end > now || e.end == e.start && e.start + 1 > now);
            }
        }
    }
}
