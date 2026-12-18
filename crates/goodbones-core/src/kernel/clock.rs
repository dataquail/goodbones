//! The clock a policy is judged by: the process's, or `ARCHITECTURE_NOW` pinning it, read as
//! `Date.parse` reads a date.

use crate::kernel::value::json_quote;

/// Why `ARCHITECTURE_NOW` was refused: the sentence the TypeScript host throws.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("ARCHITECTURE_NOW is {quoted}, which is not a date.")]
pub struct NowInvalid {
    quoted: String,
}

/// The clock, in epoch milliseconds: `pinned` (`ARCHITECTURE_NOW`: epoch milliseconds or a date)
/// when it is set and not empty, else `clock`.
pub fn now_of(pinned: Option<&str>, clock: f64) -> Result<f64, NowInvalid> {
    let Some(pinned) = pinned.filter(|one| !one.is_empty()) else {
        return Ok(clock);
    };
    let parsed = if pinned.bytes().all(|one| one.is_ascii_digit()) {
        pinned.parse::<f64>().ok()
    } else {
        parse_date(pinned)
    };
    parsed.ok_or_else(|| NowInvalid {
        quoted: json_quote(pinned),
    })
}

/// `new Date(ms).toISOString().slice(0, 10)`: the UTC date of an instant.
pub fn iso_date(ms: f64) -> String {
    #[allow(clippy::cast_possible_truncation)]
    let days = (ms / 86_400_000.0).floor() as i64;
    civil_from_days(days)
}

/// Days from 1970-01-01 to a proleptic Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let of_year = (153 * month_index + 2) / 5 + day - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    era * 146_097 + of_era_days - 719_468
}

/// The date a number of days after 1970-01-01 falls on, as `YYYY-MM-DD`.
fn civil_from_days(days: i64) -> String {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

fn digits(text: &str, count: usize) -> Option<(i64, &str)> {
    let head = text.get(..count)?;
    if !head.bytes().all(|one| one.is_ascii_digit()) {
        return None;
    }
    Some((head.parse().ok()?, text.get(count..)?))
}

fn expect(text: &str, prefix: char) -> Option<&str> {
    text.strip_prefix(prefix)
}

/// `Date.parse` for the ISO 8601 forms: `YYYY`, `YYYY-MM`, `YYYY-MM-DD`, each optionally followed
/// by `THH:mm`, `:ss`, `.sss` and `Z` or `±HH:mm`. A date-time without an offset is read as UTC,
/// where JavaScript reads it in the local zone.
pub fn parse_date(text: &str) -> Option<f64> {
    let (year, rest) = digits(text, 4)?;
    let (month, rest) = match expect(rest, '-') {
        Some(rest) => digits(rest, 2)?,
        None => (1, rest),
    };
    let (day, rest) = match expect(rest, '-') {
        Some(rest) => digits(rest, 2)?,
        None => (1, rest),
    };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut millis = 0i64;
    let mut offset = 0i64;
    let mut rest = rest;
    if let Some(time) = expect(rest, 'T') {
        let (hours, after) = digits(time, 2)?;
        let (minutes, mut after) = digits(expect(after, ':')?, 2)?;
        let mut seconds = 0;
        if let Some(more) = expect(after, ':') {
            let (value, more) = digits(more, 2)?;
            seconds = value;
            after = more;
            if let Some(fraction) = expect(after, '.') {
                let (value, more) = digits(fraction, 3)?;
                millis = value;
                after = more;
            }
        }
        if hours > 24 || minutes > 59 || seconds > 59 {
            return None;
        }
        millis += ((hours * 60 + minutes) * 60 + seconds) * 1000;
        rest = after;
        if let Some(zoned) = expect(rest, 'Z') {
            rest = zoned;
        } else if let Some(sign) = rest.chars().next().filter(|one| *one == '+' || *one == '-') {
            let (offset_hours, after) = digits(rest.get(1..)?, 2)?;
            let (offset_minutes, after) = digits(expect(after, ':')?, 2)?;
            let magnitude = (offset_hours * 60 + offset_minutes) * 60_000;
            offset = if sign == '+' { magnitude } else { -magnitude };
            rest = after;
        }
    }
    if !rest.is_empty() {
        return None;
    }
    let days = days_from_civil(year, month, day);
    #[allow(clippy::cast_precision_loss)]
    Some((days * 86_400_000 + millis - offset) as f64)
}

#[cfg(test)]
mod tests {
    use super::{civil_from_days, now_of, parse_date};

    #[test]
    fn it_reads_the_iso_dates_date_parse_reads() {
        assert_eq!(parse_date("1970-01-01"), Some(0.0));
        assert_eq!(parse_date("2026-12-18"), Some(1_797_552_000_000.0));
        assert_eq!(
            parse_date("2026-12-18T01:02:03Z"),
            Some(1_797_555_723_000.0)
        );
        assert_eq!(
            parse_date("2026-12-18T01:02:03.004+01:00"),
            Some(1_797_552_123_004.0)
        );
        assert_eq!(parse_date("2026"), Some(1_767_225_600_000.0));
        assert_eq!(parse_date("abc"), None);
        assert_eq!(parse_date("2026-13-01"), None);
        assert_eq!(civil_from_days(0), "1970-01-01");
        assert_eq!(civil_from_days(20_805), "2026-12-18");
        assert_eq!(now_of(None, 5.0), Ok(5.0));
        assert_eq!(now_of(Some(""), 5.0), Ok(5.0));
        assert_eq!(now_of(Some("7"), 5.0), Ok(7.0));
        assert_eq!(
            now_of(Some("abc"), 5.0).unwrap_err().to_string(),
            "ARCHITECTURE_NOW is \"abc\", which is not a date."
        );
    }
}
