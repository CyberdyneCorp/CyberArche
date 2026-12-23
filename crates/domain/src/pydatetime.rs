//! Date-times with an optional UTC offset, parsed and printed as Python does.
//!
//! Stored formulas and rollups were written against Python's `datetime`, where a
//! value without an offset is a different kind from one with an offset.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Utc, Weekday};
use std::cmp::Ordering;

const MICROS_PER_SECOND: i64 = 1_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PyDateTime {
    /// Wall-clock value, before applying the offset.
    pub local: NaiveDateTime,
    /// Offset from UTC in seconds; `None` for a naive value.
    pub offset: Option<i32>,
}

impl From<DateTime<Utc>> for PyDateTime {
    fn from(value: DateTime<Utc>) -> Self {
        Self {
            local: value.naive_utc(),
            offset: Some(0),
        }
    }
}

impl PyDateTime {
    /// `datetime.fromisoformat` (Python 3.11 and later).
    pub fn parse(text: &str) -> Option<Self> {
        if !text.is_ascii() {
            return None;
        }
        let (date, used) = parse_date(text)?;
        let rest = &text[used..];
        if rest.is_empty() {
            return Some(Self {
                local: date.and_time(NaiveTime::MIN),
                offset: None,
            });
        }
        // Any single character separates the date from the time.
        let (time, offset) = parse_time_and_offset(rest.get(1..)?)?;
        Some(Self {
            local: date.and_time(time),
            offset,
        })
    }

    fn utc(&self) -> Option<NaiveDateTime> {
        self.local
            .checked_sub_signed(Duration::seconds(i64::from(self.offset?)))
    }

    /// Order of two values; `None` when only one of them has an offset.
    pub fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self.offset, other.offset) {
            (None, None) => Some(self.local.cmp(&other.local)),
            (Some(_), Some(_)) => Some(self.utc()?.cmp(&other.utc()?)),
            _ => None,
        }
    }

    /// `self - other` in microseconds; `None` when only one has an offset.
    pub fn micros_since(&self, other: &Self) -> Option<i64> {
        let delta = match (self.offset, other.offset) {
            (None, None) => self.local - other.local,
            (Some(_), Some(_)) => self.utc()? - other.utc()?,
            _ => return None,
        };
        delta.num_microseconds()
    }

    pub fn plus_micros(&self, micros: i64) -> Option<Self> {
        let local = self
            .local
            .checked_add_signed(Duration::microseconds(micros))?;
        (1..=9999).contains(&local.year()).then_some(Self {
            local,
            offset: self.offset,
        })
    }

    /// `datetime.isoformat(sep)`; `str()` uses a space.
    pub fn isoformat(&self, separator: char) -> String {
        let mut out = self
            .local
            .format(&format!("%Y-%m-%d{separator}%H:%M:%S"))
            .to_string();
        let micros = self.local.and_utc().timestamp_subsec_micros();
        if micros != 0 {
            out.push_str(&format!(".{micros:06}"));
        }
        if let Some(offset) = self.offset {
            out.push_str(&format_offset(offset));
        }
        out
    }

    /// The form the API uses: ISO, with `Z` for UTC.
    pub fn api_text(&self) -> String {
        let text = self.isoformat('T');
        match text.strip_suffix("+00:00") {
            Some(local) => format!("{local}Z"),
            None => text,
        }
    }

    /// The moment in UTC. A value without an offset is taken as UTC.
    pub fn as_utc(&self) -> Option<DateTime<Utc>> {
        let offset = Duration::seconds(self.offset.unwrap_or(0).into());
        Some(self.local.checked_sub_signed(offset)?.and_utc())
    }
}

fn format_offset(offset: i32) -> String {
    let sign = if offset < 0 { '-' } else { '+' };
    let total = offset.abs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if seconds == 0 {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds:02}")
    }
}

/// `str(timedelta)`.
pub fn format_timedelta(micros: i64) -> String {
    let seconds = micros.div_euclid(MICROS_PER_SECOND);
    let fraction = micros.rem_euclid(MICROS_PER_SECOND);
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    let mut out = String::new();
    if days != 0 {
        let plural = if days.abs() == 1 { "" } else { "s" };
        out.push_str(&format!("{days} day{plural}, "));
    }
    out.push_str(&format!(
        "{}:{:02}:{:02}",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    ));
    if fraction != 0 {
        out.push_str(&format!(".{fraction:06}"));
    }
    out
}

/// The ISO 8601 duration the API uses, where a year is 365 days.
pub fn api_duration(micros: i64) -> String {
    let size = micros.unsigned_abs();
    let seconds = size / 1_000_000;
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    let part = |amount: u64, unit: char| match amount {
        0 => String::new(),
        _ => format!("{amount}{unit}"),
    };
    let fraction = match size % 1_000_000 {
        0 => String::new(),
        micros => format!(".{micros:06}").trim_end_matches('0').to_owned(),
    };
    let whole = rest % 60;
    let date = part(days / 365, 'Y') + &part(days % 365, 'D');
    let mut time = part(rest / 3600, 'H') + &part(rest / 60 % 60, 'M');
    if whole != 0 || !fraction.is_empty() || (date.is_empty() && time.is_empty()) {
        time.push_str(&format!("{whole}{fraction}S"));
    }
    let sign = if micros < 0 { "-" } else { "" };
    let separator = if time.is_empty() { "" } else { "T" };
    format!("{sign}P{date}{separator}{time}")
}

fn digits(text: &str, start: usize, len: usize) -> Option<u32> {
    let part = text.get(start..start + len)?;
    part.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| part.parse().ok())?
}

/// The date and the number of bytes it used.
fn parse_date(text: &str) -> Option<(NaiveDate, usize)> {
    let year = i32::try_from(digits(text, 0, 4)?)
        .ok()
        .filter(|y| *y >= 1)?;
    let bytes = text.as_bytes();
    let extended = bytes.get(4) == Some(&b'-');
    let start = if extended { 5 } else { 4 };
    if bytes.get(start) == Some(&b'W') {
        return parse_week_date(text, year, start + 1, extended);
    }
    let month = digits(text, start, 2)?;
    let day_start = if extended { start + 3 } else { start + 2 };
    if extended && bytes.get(start + 2) != Some(&b'-') {
        return None;
    }
    let day = digits(text, day_start, 2)?;
    Some((NaiveDate::from_ymd_opt(year, month, day)?, day_start + 2))
}

fn parse_week_date(
    text: &str,
    year: i32,
    start: usize,
    extended: bool,
) -> Option<(NaiveDate, usize)> {
    let week = digits(text, start, 2)?;
    let mut end = start + 2;
    let mut day = 1;
    let day_start = if extended { end + 1 } else { end };
    let has_day = !extended || text.as_bytes().get(end) == Some(&b'-');
    if has_day && let Some(value) = digits(text, day_start, 1) {
        day = value;
        end = day_start + 1;
    }
    let weekday = Weekday::try_from(u8::try_from(day.checked_sub(1)?).ok()?).ok()?;
    Some((NaiveDate::from_isoywd_opt(year, week, weekday)?, end))
}

fn parse_time_and_offset(text: &str) -> Option<(NaiveTime, Option<i32>)> {
    let split = text.find(['+', '-', 'Z', 'z']);
    let (clock, zone) = text.split_at(split.unwrap_or(text.len()));
    let (seconds, micros) = parse_clock(clock)?;
    let nanos = u32::try_from(micros * 1000).ok()?;
    let time = NaiveTime::from_num_seconds_from_midnight_opt(seconds, nanos)?;
    if zone.is_empty() {
        return Some((time, None));
    }
    if zone.eq_ignore_ascii_case("z") {
        return (zone == "Z").then_some((time, Some(0)));
    }
    let (offset, _) = parse_clock(&zone[1..])?;
    let offset = i32::try_from(offset).ok()?;
    let signed = if zone.starts_with('-') {
        -offset
    } else {
        offset
    };
    Some((time, Some(signed)))
}

/// `HH[:MM[:SS[.ffffff]]]`, with or without colons, as seconds and microseconds.
fn parse_clock(text: &str) -> Option<(u32, i64)> {
    let (whole, fraction) = match text.find(['.', ',']) {
        Some(at) => (&text[..at], Some(&text[at + 1..])),
        None => (text, None),
    };
    let extended = whole.as_bytes().get(2) == Some(&b':');
    let step = if extended { 3 } else { 2 };
    let expected = |count: usize| count * 2 + if extended { count - 1 } else { 0 };
    let count = (1..=3).find(|count| expected(*count) == whole.len())?;
    let mut parts = [0u32; 3];
    for (index, part) in parts.iter_mut().enumerate().take(count) {
        if extended && index > 0 && whole.as_bytes()[index * step - 1] != b':' {
            return None;
        }
        *part = digits(whole, index * step, 2)?;
    }
    let [hours, minutes, seconds] = parts;
    if hours > 23 || minutes > 59 || seconds > 59 || (fraction.is_some() && count != 3) {
        return None;
    }
    let micros = fraction.map_or(Some(0), parse_fraction)?;
    Some((hours * 3600 + minutes * 60 + seconds, micros))
}

fn parse_fraction(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    format!("{:0<6}", &text[..text.len().min(6)]).parse().ok()
}
