//! Reads a calendar file (`.ics`, the format every calendar exports and
//! publishes) and says what comes next. Only what the panel shows is read:
//! each event's start, end, title and place, and how it repeats: every so
//! many days, weeks, months or years, on given weekdays, on a weekday of
//! the month ("the second Tuesday", "the last Friday"), until a date or a
//! number of times, without the dates taken out of it and with those that
//! were moved where they were moved to. A rule that says more than that is
//! shown once, at its first time, sooner than at wrong times.
//!
//! Times are kept as seconds since 1970 in UTC. A time written with a `Z`
//! is UTC already; any other is of the zone it names, or of this PC's: the
//! caller's [`Clock`] says how far that is from UTC.

/// One event, once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    pub title: String,
    pub place: String,
}

/// How far (seconds) a zone's clock is from UTC when it reads the given
/// time (seconds since 1970, as written): of the zone a calendar names, or
/// this PC's (none).
pub type Clock<'a> = &'a dyn Fn(Option<&str>, i64) -> i64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Every {
    Day,
    Week,
    Month,
    Year,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Repeat {
    every: Every,
    interval: i64,
    until: Option<i64>,
    count: Option<u32>,
    /// On these weekdays (0 a Monday); in a month the so-manieth of them,
    /// from its end when below 0 (0: each).
    days: Vec<(i64, i64)>,
    /// Of a month's days found so, the so-manieth only.
    pick: Option<i64>,
    /// The day of the month (from its end when below 0), and the month.
    month_day: Option<i64>,
    month: Option<i64>,
    /// The weekday a week begins with.
    week_start: i64,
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

/// The weekday of a day counted from 1970 (0 a Monday).
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

fn number(text: &str) -> Option<i64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// A date or a time as a calendar wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Written {
    /// Seconds since 1970, by the clock it was written for.
    at: i64,
    by: By,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum By {
    Utc,
    /// A whole day, this PC's.
    Day,
    /// The clock of the zone named, or this PC's.
    Zone(Option<String>),
}

impl Written {
    /// `at`, read by the same clock, in UTC.
    fn utc(&self, at: i64, clock: Clock) -> i64 {
        match &self.by {
            By::Utc => at,
            By::Day => at - clock(None, at),
            By::Zone(zone) => at - clock(zone.as_deref(), at),
        }
    }

    fn instant(&self, clock: Clock) -> i64 {
        self.utc(self.at, clock)
    }
}

/// A date or date-time as calendars write it (`20260314` or
/// `20260314T093000` with an optional `Z`), in `zone` when that is named.
fn when(value: &str, zone: Option<&str>) -> Option<Written> {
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
        return Some(Written {
            at: day,
            by: By::Day,
        });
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
    let by = if utc {
        By::Utc
    } else {
        By::Zone(zone.map(str::to_owned))
    };
    Some(Written {
        at: day + h * 3600 + mi * 60 + s,
        by,
    })
}

/// The zone a line's name part gives (`DTSTART;TZID=Europe/Paris`).
fn zone_of(name: &str) -> Option<&str> {
    name.split(';').skip(1).find_map(|p| {
        let (key, value) = p.split_once('=')?;
        let value = value.trim().trim_matches('"');
        (key.trim().eq_ignore_ascii_case("TZID") && !value.is_empty()).then_some(value)
    })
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

/// `MO`, `2TU`, `-1FR`: which of them in a month (0: each), and the weekday.
fn day_named(text: &str) -> Option<(i64, i64)> {
    const NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
    let text = text.trim().to_ascii_uppercase();
    let at = text.len().checked_sub(2)?;
    let (nth, name) = (text.get(..at)?, text.get(at..)?);
    let weekday = NAMES.iter().position(|n| *n == name)? as i64;
    let nth = if nth.is_empty() { 0 } else { small(nth)? };
    Some((nth, weekday))
}

/// A signed number of a rule.
fn small(text: &str) -> Option<i64> {
    let n: i64 = text.trim().parse().ok()?;
    (n != 0 && n.abs() <= 366).then_some(n)
}

/// The rule in `value`; `None` when it says something not read here.
fn repeat(value: &str, clock: Clock) -> Option<Repeat> {
    let mut rule = Repeat {
        every: Every::Day,
        interval: 1,
        until: None,
        count: None,
        days: Vec::new(),
        pick: None,
        month_day: None,
        month: None,
        week_start: 0,
    };
    let mut known = false;
    for part in value.split(';').filter(|p| !p.trim().is_empty()) {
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
            "INTERVAL" => {
                rule.interval = v.trim().parse().ok().filter(|n| (1..=10_000).contains(n))?;
            }
            "UNTIL" => {
                rule.until = when(v, None).map(|w| {
                    // A day is meant to its end.
                    let day = if w.by == By::Day { 86_399 } else { 0 };
                    w.instant(clock) + day
                });
            }
            "COUNT" => rule.count = v.trim().parse().ok(),
            "BYDAY" => {
                rule.days = v.split(',').map(day_named).collect::<Option<_>>()?;
            }
            "BYSETPOS" => rule.pick = Some(small(v)?),
            "BYMONTHDAY" => rule.month_day = Some(small(v)?),
            "BYMONTH" => rule.month = Some(small(v).filter(|m| (1..=12).contains(m))?),
            "WKST" => rule.week_start = day_named(v)?.1,
            "BYYEARDAY" | "BYWEEKNO" => return None,
            _ => {}
        }
    }
    let monthly = matches!(rule.every, Every::Month | Every::Year);
    let odd = if monthly {
        // "The 20th Monday of the year"; a weekday that is also the 13th.
        rule.every == Every::Year && !rule.days.is_empty() && rule.month.is_none()
            || rule.every == Every::Month && rule.month.is_some()
            || !rule.days.is_empty() && rule.month_day.is_some()
    } else {
        rule.days.iter().any(|(nth, _)| *nth != 0)
            || rule.month_day.is_some()
            || rule.month.is_some()
            || rule.pick.is_some()
    };
    (known && !odd).then_some(rule)
}

/// The days of month `m` of year `y` that `rule` names; `d` is the first
/// time's.
fn month_days(rule: &Repeat, y: i64, m: i64, d: i64) -> Vec<i64> {
    let first = days_from_civil(y, m, 1);
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    let len = days_from_civil(ny, nm, 1) - first;
    if rule.days.is_empty() {
        // A day the month doesn't have (the 31st, 29 February) is no time
        // of this event.
        let day = rule.month_day.unwrap_or(d);
        let day = if day < 0 { len + 1 + day } else { day };
        return if (1..=len).contains(&day) {
            vec![first + day - 1]
        } else {
            Vec::new()
        };
    }
    let mut out: Vec<i64> = Vec::new();
    for &(nth, name) in &rule.days {
        let all: Vec<i64> = (first..first + len)
            .filter(|day| weekday(*day) == name)
            .collect();
        match nth {
            0 => out.extend(all),
            n => out.extend(picked(&all, n)),
        }
    }
    out.sort_unstable();
    out.dedup();
    match rule.pick {
        Some(n) => picked(&out, n).into_iter().collect(),
        None => out,
    }
}

/// The `n`th of `all`, from its end when below 0.
fn picked(all: &[i64], n: i64) -> Option<i64> {
    let at = if n < 0 { all.len() as i64 + n } else { n - 1 };
    usize::try_from(at).ok().and_then(|at| all.get(at)).copied()
}

/// The days of the `k`th round of `rule`, for an event first on `day`.
fn round(rule: &Repeat, day: i64, k: i64) -> Vec<i64> {
    let step = k * rule.interval;
    let (y, m, d) = civil_from_days(day);
    match rule.every {
        Every::Day => {
            let at = day + step;
            let on = rule.days.is_empty() || rule.days.iter().any(|(_, w)| *w == weekday(at));
            on.then_some(at).into_iter().collect()
        }
        Every::Week if rule.days.is_empty() => vec![day + 7 * step],
        Every::Week => {
            let from = |w: i64| (w - rule.week_start).rem_euclid(7);
            let week = day - from(weekday(day)) + 7 * step;
            let mut days: Vec<i64> = rule.days.iter().map(|(_, w)| week + from(*w)).collect();
            days.sort_unstable();
            days.dedup();
            days
        }
        Every::Month => {
            let total = y * 12 + (m - 1) + step;
            month_days(rule, total.div_euclid(12), total.rem_euclid(12) + 1, d)
        }
        Every::Year => month_days(rule, y + step, rule.month.unwrap_or(m), d),
    }
}

/// How many rounds are looked through for the next time, at most.
const LOOKED: i64 = 4000;

/// An event as the calendar has it.
#[derive(Debug, Default)]
struct Raw {
    id: String,
    start: Option<Written>,
    end: Option<Written>,
    rule: Option<Repeat>,
    /// Times taken out of it.
    without: Vec<i64>,
    /// The time of the event of the same id that this one stands for.
    instead_of: Option<i64>,
    cancelled: bool,
    title: String,
    place: String,
}

impl Raw {
    /// The first time it is still to come (ends after `now`).
    fn next(&self, now: i64, clock: Clock) -> Option<Event> {
        let first = self.start.as_ref()?;
        let start = first.instant(clock);
        let all_day = first.by == By::Day;
        let length = self
            .end
            .as_ref()
            .map(|e| e.instant(clock) - start)
            .filter(|l| *l >= 0)
            .unwrap_or(if all_day { 86_400 } else { 0 });
        let event = |start: i64| Event {
            start,
            end: start + length,
            all_day,
            title: self.title.clone(),
            place: self.place.clone(),
        };
        let Some(rule) = &self.rule else {
            return (start + length > now).then(|| event(start));
        };
        let (day, time) = (first.at.div_euclid(86_400), first.at.rem_euclid(86_400));
        // Straight to the neighbourhood of now, for events that began long
        // ago; those that end after so many times are counted from the first.
        let unit = match rule.every {
            Every::Day => 86_400,
            Every::Week => 7 * 86_400,
            Every::Month => 31 * 86_400,
            Every::Year => 366 * 86_400,
        } * rule.interval;
        let from = match rule.count {
            Some(_) => 0,
            None => ((now - start - length) / unit - 2).max(0),
        };
        let mut nth = 0u32;
        for k in from..from + LOOKED {
            for at in round(rule, day, k) {
                if at < day {
                    continue;
                }
                nth += 1;
                if rule.count.is_some_and(|c| nth > c) {
                    return None;
                }
                let start = first.utc(at * 86_400 + time, clock);
                if rule.until.is_some_and(|u| start > u) {
                    return None;
                }
                if start + length > now && !self.without.contains(&start) {
                    return Some(event(start));
                }
            }
        }
        None
    }
}

/// The largest calendar read: a published calendar of years is a few
/// megabytes.
pub const LARGEST: usize = 8 * 1024 * 1024;

/// The events of a calendar's text that are still to come at `now`, soonest
/// first, at most `most` of them.
pub fn coming(text: &str, now: i64, clock: Clock, most: usize) -> Vec<Event> {
    if text.len() > LARGEST {
        return Vec::new();
    }
    let mut all = events(text, clock);
    // A time that was moved, or called off on its own, is an event of the
    // same id beside the one that repeats.
    let mut moved: std::collections::HashMap<String, Vec<i64>> = std::collections::HashMap::new();
    for raw in &all {
        if let (Some(at), false) = (raw.instead_of, raw.id.is_empty()) {
            moved.entry(raw.id.clone()).or_default().push(at);
        }
    }
    for raw in all.iter_mut().filter(|r| r.instead_of.is_none()) {
        if let Some(at) = moved.get(&raw.id) {
            raw.without.extend(at);
        }
    }
    let mut out: Vec<Event> = all
        .iter()
        .filter(|raw| !raw.cancelled)
        .filter_map(|raw| raw.next(now, clock))
        .collect();
    out.sort_by_key(|e| e.start);
    out.truncate(most);
    out
}

/// Every event in `text`.
fn events(text: &str, clock: Clock) -> Vec<Raw> {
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
    let mut out: Vec<Raw> = Vec::new();
    let mut open: Option<Raw> = None;
    // An alarm inside an event has lines of its own.
    let mut inside = 0u32;
    for line in &lines {
        if line.eq_ignore_ascii_case("BEGIN:VEVENT") {
            open = Some(Raw::default());
            inside = 0;
            continue;
        }
        if line.eq_ignore_ascii_case("END:VEVENT") {
            out.extend(open.take());
            continue;
        }
        let Some(event) = open.as_mut() else {
            continue;
        };
        let Some((name, value)) = split(line) else {
            continue;
        };
        let key = name.split(';').next().unwrap_or(name).to_ascii_uppercase();
        match key.as_str() {
            "BEGIN" => inside += 1,
            "END" => inside = inside.saturating_sub(1),
            _ if inside > 0 => {}
            "UID" => event.id = value.trim().to_owned(),
            "DTSTART" => event.start = when(value, zone_of(name)).or(event.start.take()),
            "DTEND" => event.end = when(value, zone_of(name)).or(event.end.take()),
            "SUMMARY" => event.title = plain(value),
            "LOCATION" => event.place = plain(value),
            "RRULE" => event.rule = repeat(value, clock),
            "EXDATE" => {
                let zone = zone_of(name);
                let taken = value.split(',').filter_map(|v| when(v, zone));
                event.without.extend(taken.map(|w| w.instant(clock)));
            }
            "RECURRENCE-ID" => {
                event.instead_of = when(value, zone_of(name)).map(|w| w.instant(clock));
            }
            "STATUS" => event.cancelled = value.trim().eq_ignore_ascii_case("CANCELLED"),
            _ => {}
        }
    }
    out
}

/// A line's name part and its value: parted at the first `:` that is not in
/// quotes (`TZID="GMT+01:00"`).
fn split(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    let at = line.find(|c| {
        quoted ^= c == '"';
        c == ':' && !quoted
    })?;
    Some((&line[..at], &line[at + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With every clock `off` seconds from UTC.
    fn coming(text: &str, now: i64, off: i64, most: usize) -> Vec<Event> {
        super::coming(text, now, &|_, _| off, most)
    }

    /// The next `n` starts of the one event with `lines`, as if a moment
    /// after each.
    fn starts(lines: &str, mut now: i64, n: usize) -> Vec<i64> {
        let text = format!("BEGIN:VEVENT\n{lines}\nEND:VEVENT\n");
        let mut out = Vec::new();
        while out.len() < n {
            let Some(next) = coming(&text, now, 0, 1).pop() else {
                break;
            };
            now = next.start;
            out.push(next.start);
        }
        out
    }

    /// A work calendar's daily meeting was never shown, and "the second
    /// Tuesday" on the same day number of every month.
    #[test]
    fn weekdays_repeat_on_their_days() {
        // Tuesday, 6 January 2026.
        let days = "DTSTART:20260106T090000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR";
        let got = starts(days, at(2026, 3, 5, 12, 0), 3);
        assert_eq!(
            got,
            [6, 9, 10].map(|d| at(2026, 3, d, 9, 0)),
            "a Friday, and over the weekend"
        );
        // Every other week, Tuesday and Thursday.
        let days = "DTSTART:20260106T090000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,TH";
        let got = starts(days, at(2026, 1, 1, 0, 0), 4);
        assert_eq!(got, [6, 8, 20, 22].map(|d| at(2026, 1, d, 9, 0)));
        let counted = "DTSTART:20260106T090000Z\nRRULE:FREQ=WEEKLY;COUNT=3;BYDAY=TU,TH";
        let got = starts(counted, at(2026, 1, 1, 0, 0), 9);
        assert_eq!(got, [6, 8, 13].map(|d| at(2026, 1, d, 9, 0)));
        // Weeks from Sunday: the Sunday belongs to the week of its Monday.
        let sundays = "DTSTART:20260104T090000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;WKST=SU;BYDAY=SU,MO";
        let got = starts(sundays, at(2026, 1, 1, 0, 0), 4);
        assert_eq!(got, [4, 5, 18, 19].map(|d| at(2026, 1, d, 9, 0)));
    }

    #[test]
    fn a_weekday_of_the_month_is_found() {
        let now = at(2026, 1, 1, 0, 0);
        let second = "DTSTART:20260113T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=2TU";
        let want = [(1, 13), (2, 10), (3, 10), (4, 14)].map(|(m, d)| at(2026, m, d, 9, 0));
        assert_eq!(starts(second, now, 4), want);
        // The same as Outlook writes it.
        let picked = "DTSTART:20260113T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=TU;BYSETPOS=2";
        assert_eq!(starts(picked, now, 4), want);
        let last = "DTSTART:20260130T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=-1FR";
        let want = [(1, 30), (2, 27), (3, 27)].map(|(m, d)| at(2026, m, d, 9, 0));
        assert_eq!(starts(last, now, 3), want);
        let work = "DTSTART:20260130T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1";
        let want = [(1, 30), (2, 27), (3, 31)].map(|(m, d)| at(2026, m, d, 9, 0));
        assert_eq!(starts(work, now, 3), want);
        let end = "DTSTART:20260131T090000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1";
        let want = [(1, 31), (2, 28), (3, 31)].map(|(m, d)| at(2026, m, d, 9, 0));
        assert_eq!(starts(end, now, 3), want);
        let yearly = "DTSTART:20250330T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU";
        assert_eq!(starts(yearly, now, 1), [at(2026, 3, 29, 1, 0)]);
        // What is not read is shown once.
        let odd = "DTSTART:20260106T090000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=20;BYDAY=MO";
        assert_eq!(starts(odd, now, 3), [at(2026, 1, 6, 9, 0)]);
    }

    /// A cancelled date was shown, and a moved one twice.
    #[test]
    fn dates_taken_out_and_moved_are_where_they_are() {
        let text = "BEGIN:VEVENT\nUID:a\nDTSTART:20260105T090000Z\nRRULE:FREQ=WEEKLY\nEXDATE:20260112T090000Z,20260119T090000Z\nSUMMARY:Call\nBEGIN:VALARM\nSUMMARY:Alarm\nEND:VALARM\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20260126T090000Z\nDTSTART:20260127T150000Z\nSUMMARY:Call, moved\nEND:VEVENT\nBEGIN:VEVENT\nUID:a\nRECURRENCE-ID:20260202T090000Z\nDTSTART:20260202T090000Z\nSTATUS:CANCELLED\nSUMMARY:Call\nEND:VEVENT\n";
        let next = |now: i64| {
            let all = coming(text, now, 0, 9);
            all.into_iter()
                .map(|e| (e.title, e.start))
                .collect::<Vec<_>>()
        };
        let moved = ("Call, moved".to_owned(), at(2026, 1, 27, 15, 0));
        let later = ("Call".to_owned(), at(2026, 2, 9, 9, 0));
        assert_eq!(next(at(2026, 1, 6, 0, 0)), [moved, later]);
    }

    /// A weekly call made in London showed three hours early in Riyadh.
    #[test]
    fn a_time_is_of_the_zone_it_names() {
        let clock = |zone: Option<&str>, at: i64| match zone {
            // Summer time from 29 March.
            Some("Europe/London") => {
                i64::from(at >= super::days_from_civil(2026, 3, 29) * 86_400) * 3600
            }
            Some(_) => 9 * 3600,
            None => 3 * 3600,
        };
        let text = "BEGIN:VEVENT\nDTSTART;TZID=Europe/London:20260106T090000\nRRULE:FREQ=WEEKLY\nEXDATE;TZID=Europe/London:20260331T090000\nSUMMARY:x\nEND:VEVENT\n";
        let next = |now: i64| super::coming(text, now, &clock, 1)[0].start;
        assert_eq!(next(at(2026, 1, 1, 0, 0)), at(2026, 1, 6, 9, 0));
        // At nine by London's clock in summer too; the 31st is taken out.
        assert_eq!(next(at(2026, 3, 30, 0, 0)), at(2026, 4, 7, 8, 0));
        assert_eq!(
            zone_of("DTSTART;VALUE=DATE-TIME;TZID=\"GMT+01:00\""),
            Some("GMT+01:00")
        );
        assert_eq!(
            split("DTSTART;TZID=\"GMT+01:00\":2026"),
            Some(("DTSTART;TZID=\"GMT+01:00\"", "2026"))
        );
        // One until a day goes on to the end of that day.
        let until = "DTSTART:20260106T090000Z\nRRULE:FREQ=DAILY;UNTIL=20260107";
        assert_eq!(starts(until, 0, 9).len(), 2);
    }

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
