//! The clock a policy is judged by: the process's, or `ARCHITECTURE_NOW` pinning it, read as
//! `Date.parse` reads a date: V8's `DateParser` (`src/date/dateparser*.{h,cc}`), the ES5 ISO
//! form first and the legacy, Safari-compatible form for whatever it leaves.
//!
//! One approximation: a form V8 reads in the local time zone (an ISO date-time with no offset,
//! and every legacy form with no zone) is read here as UTC, which agrees with Node only where
//! the local zone is UTC.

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
    #[expect(
        clippy::cast_possible_truncation,
        reason = "`as` saturates, so a day count past i64 is clamped rather than wrapped; an instant past a valid date is not yet refused (#268)"
    )]
    let days = (ms / 86_400_000.0).floor() as i64;
    civil_from_days(days)
}

/// `new Date(ms).toISOString()`: an instant to the millisecond, in UTC. A year past 9999 or
/// before 0 is written with its sign and six digits, as JavaScript writes it.
pub fn iso_instant(ms: f64) -> String {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "`as` saturates, so milliseconds past i64 are clamped rather than wrapped; an instant past a valid date is not yet refused (#268)"
    )]
    let whole = ms.trunc() as i64;
    let date = civil_from_days(whole.div_euclid(86_400_000));
    let date = match date.split_once('-') {
        Some((year, rest)) if year.len() > 4 => format!("+{year:0>6}-{rest}"),
        Some(("", rest)) => format!("-{rest:0>12}"),
        _ => date,
    };
    let of_day = whole.rem_euclid(86_400_000);
    format!(
        "{date}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3_600_000,
        of_day / 60_000 % 60,
        of_day / 1000 % 60,
        of_day % 1000
    )
}

/// Days from 1970-01-01 to a proleptic Gregorian date, `month` 1-based.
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

/// V8's `kNone`: a slot nothing filled.
const NONE: i64 = i32::MAX as i64;
/// `kMaxSignificantDigits`: a numeral's digits past the ninth are read and dropped.
const MAX_SIGNIFICANT_DIGITS: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeywordType {
    Invalid,
    MonthName,
    TimeZoneName,
    TimeSeparator,
    AmPm,
}

/// `KeywordTable`: the three-letter prefix, the type, the value.
const KEYWORDS: [(&[u8; 3], KeywordType, i64); 28] = [
    (b"jan", KeywordType::MonthName, 1),
    (b"feb", KeywordType::MonthName, 2),
    (b"mar", KeywordType::MonthName, 3),
    (b"apr", KeywordType::MonthName, 4),
    (b"may", KeywordType::MonthName, 5),
    (b"jun", KeywordType::MonthName, 6),
    (b"jul", KeywordType::MonthName, 7),
    (b"aug", KeywordType::MonthName, 8),
    (b"sep", KeywordType::MonthName, 9),
    (b"oct", KeywordType::MonthName, 10),
    (b"nov", KeywordType::MonthName, 11),
    (b"dec", KeywordType::MonthName, 12),
    (b"am\0", KeywordType::AmPm, 0),
    (b"pm\0", KeywordType::AmPm, 12),
    (b"ut\0", KeywordType::TimeZoneName, 0),
    (b"utc", KeywordType::TimeZoneName, 0),
    (b"z\0\0", KeywordType::TimeZoneName, 0),
    (b"gmt", KeywordType::TimeZoneName, 0),
    (b"cdt", KeywordType::TimeZoneName, -5),
    (b"cst", KeywordType::TimeZoneName, -6),
    (b"edt", KeywordType::TimeZoneName, -4),
    (b"est", KeywordType::TimeZoneName, -5),
    (b"mdt", KeywordType::TimeZoneName, -6),
    (b"mst", KeywordType::TimeZoneName, -7),
    (b"pdt", KeywordType::TimeZoneName, -7),
    (b"pst", KeywordType::TimeZoneName, -8),
    (b"t\0\0", KeywordType::TimeSeparator, 0),
    (b"\0\0\0", KeywordType::Invalid, 0),
];

/// `KeywordTable::Lookup`: a word longer than its keyword matches only a month name.
fn keyword(prefix: [u32; 3], length: usize) -> (KeywordType, i64) {
    for (letters, kind, value) in KEYWORDS {
        if kind == KeywordType::Invalid {
            break;
        }
        let matched = letters
            .iter()
            .zip(prefix)
            .all(|(letter, unit)| u32::from(*letter) == unit);
        if matched && (length <= 3 || kind == KeywordType::MonthName) {
            return (kind, value);
        }
    }
    (KeywordType::Invalid, 0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    Invalid,
    Unknown,
    EndOfInput,
    WhiteSpace,
    Number {
        value: i64,
        length: usize,
    },
    Symbol(u16),
    Keyword {
        kind: KeywordType,
        value: i64,
        length: usize,
    },
}

impl Token {
    fn is_number(self) -> bool {
        matches!(self, Self::Number { .. })
    }
    fn is_fixed_length_number(self, wanted: usize) -> bool {
        matches!(self, Self::Number { length, .. } if length == wanted)
    }
    fn number(self) -> i64 {
        match self {
            Self::Number { value, .. } => value,
            Self::Invalid
            | Self::Unknown
            | Self::EndOfInput
            | Self::WhiteSpace
            | Self::Symbol(_)
            | Self::Keyword { .. } => 0,
        }
    }
    fn is_symbol(self, symbol: u8) -> bool {
        self == Self::Symbol(u16::from(symbol))
    }
    fn is_ascii_sign(self) -> bool {
        self.is_symbol(b'+') || self.is_symbol(b'-')
    }
    fn ascii_sign(self) -> i64 {
        if self.is_symbol(b'-') { -1 } else { 1 }
    }
    fn is_keyword_type(self, wanted: KeywordType) -> bool {
        matches!(self, Self::Keyword { kind, .. } if kind == wanted)
    }
    fn is_keyword_z(self) -> bool {
        matches!(
            self,
            Self::Keyword {
                kind: KeywordType::TimeZoneName,
                value: 0,
                length: 1
            }
        )
    }
}

/// `IsWhiteSpaceChar`, over a UTF-16 unit: what ends a word.
fn is_white_space(unit: u16) -> bool {
    matches!(
        unit,
        0x09 | 0x0B | 0x0C | 0x20 | 0xA0 | 0x1680 | 0x2000
            ..=0x200A | 0x202F | 0x205F | 0x3000 | 0xFEFF
    )
}

/// `IsWhiteSpaceOrLineTerminator`: what `SkipWhiteSpace` skips.
fn is_white_space_or_line_terminator(unit: u16) -> bool {
    is_white_space(unit) || matches!(unit, 0x0A | 0x0D | 0x2028 | 0x2029)
}

/// `DateStringTokenizer` over `InputReader`: the text as UTF-16 units, one token of lookahead.
struct Scanner {
    units: Vec<u16>,
    at: usize,
    next: Token,
}

impl Scanner {
    fn new(text: &str) -> Self {
        let mut scanner = Self {
            units: text.encode_utf16().collect(),
            at: 0,
            next: Token::EndOfInput,
        };
        scanner.next = scanner.scan();
        scanner
    }

    fn unit(&self) -> Option<u16> {
        self.units.get(self.at).copied()
    }

    fn is_digit(&self) -> bool {
        self.unit()
            .is_some_and(|unit| (0x30..=0x39).contains(&unit))
    }

    fn skip(&mut self, wanted: u8) -> bool {
        if self.unit() == Some(u16::from(wanted)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn scan(&mut self) -> Token {
        let Some(unit) = self.unit() else {
            return Token::EndOfInput;
        };
        let start = self.at;
        if self.is_digit() {
            // `ReadUnsignedNumeral`: leading zeros skipped, nine significant digits kept.
            while self.unit() == Some(0x30) {
                self.at += 1;
            }
            let mut value = 0i64;
            let mut digits = 0;
            while let Some(digit) = self.unit().filter(|_| self.is_digit()) {
                if digits < MAX_SIGNIFICANT_DIGITS {
                    value = value * 10 + i64::from(digit - 0x30);
                }
                digits += 1;
                self.at += 1;
            }
            return Token::Number {
                value,
                length: self.at - start,
            };
        }
        for symbol in *b":-+.)" {
            if self.skip(symbol) {
                return Token::Symbol(u16::from(symbol));
            }
        }
        if unit >= u16::from(b'A') && !is_white_space(unit) {
            // `ReadWord`: the first three units lowered by `| 0x20`.
            let mut prefix = [0u32; 3];
            let mut length = 0;
            while let Some(unit) = self
                .unit()
                .filter(|unit| *unit >= u16::from(b'A') && !is_white_space(*unit))
            {
                if let Some(slot) = prefix.get_mut(length) {
                    *slot = u32::from(unit | 0x20);
                }
                length += 1;
                self.at += 1;
            }
            let (kind, value) = keyword(prefix, length);
            return Token::Keyword {
                kind,
                value,
                length,
            };
        }
        if is_white_space_or_line_terminator(unit) {
            while self.unit().is_some_and(is_white_space_or_line_terminator) {
                self.at += 1;
            }
            return Token::WhiteSpace;
        }
        if unit == u16::from(b'(') {
            // `SkipParentheses`.
            let mut balance = 0;
            loop {
                match self.unit() {
                    Some(0x29) => balance -= 1,
                    Some(0x28) => balance += 1,
                    _ => {}
                }
                self.at += 1;
                if balance <= 0 || self.unit().is_none() {
                    break;
                }
            }
            return Token::Unknown;
        }
        self.at += 1;
        Token::Unknown
    }

    fn next(&mut self) -> Token {
        let current = self.next;
        self.next = self.scan();
        current
    }

    fn peek(&self) -> Token {
        self.next
    }

    fn skip_symbol(&mut self, symbol: u8) -> bool {
        if self.next.is_symbol(symbol) {
            self.next();
            true
        } else {
            false
        }
    }
}

fn is_month(n: i64) -> bool {
    (1..=12).contains(&n)
}
fn is_day(n: i64) -> bool {
    (1..=31).contains(&n)
}
fn is_hour(n: i64) -> bool {
    (0..=23).contains(&n)
}
fn is_minute(n: i64) -> bool {
    (0..=59).contains(&n)
}
fn is_second(n: i64) -> bool {
    (0..=59).contains(&n)
}
fn is_millisecond(n: i64) -> bool {
    (0..=999).contains(&n)
}

#[derive(Default)]
struct DayComposer {
    comp: Vec<i64>,
    named_month: Option<i64>,
    is_iso_date: bool,
}

impl DayComposer {
    fn add(&mut self, n: i64) -> bool {
        if self.comp.len() < 3 {
            self.comp.push(n);
            true
        } else {
            false
        }
    }

    /// Year, 0-based month and day.
    fn write(&self) -> Option<(i64, i64, i64)> {
        if self.comp.is_empty() {
            return None;
        }
        let mut comp = self.comp.clone();
        comp.resize(3, 1);
        let &[first, second, third] = comp.as_slice() else {
            return None;
        };
        let (mut year, month, day) = match self.named_month {
            None if self.is_iso_date || !is_day(first) => (first, second, third),
            None => (third, first, second),
            Some(month) if !is_day(first) => (first, month, second),
            Some(month) => (second, month, first),
        };
        if !self.is_iso_date {
            if (0..=49).contains(&year) {
                year += 2000;
            } else if (50..=99).contains(&year) {
                year += 1900;
            }
        }
        if !is_month(month) || !is_day(day) {
            return None;
        }
        Some((year, month - 1, day))
    }
}

#[derive(Default)]
struct TimeComposer {
    comp: Vec<i64>,
    hour_offset: Option<i64>,
}

impl TimeComposer {
    fn is_empty(&self) -> bool {
        self.comp.is_empty()
    }
    fn add(&mut self, n: i64) -> bool {
        if self.comp.len() < 4 {
            self.comp.push(n);
            true
        } else {
            false
        }
    }
    fn add_final(&mut self, n: i64) -> bool {
        if !self.add(n) {
            return false;
        }
        self.comp.resize(4, 0);
        true
    }
    fn is_expecting(&self, n: i64) -> bool {
        match self.comp.len() {
            1 => is_minute(n),
            2 => is_second(n),
            3 => is_millisecond(n),
            _ => false,
        }
    }

    /// Milliseconds into the day.
    fn write(&self) -> Option<i64> {
        let mut comp = self.comp.clone();
        comp.resize(4, 0);
        let &[mut hour, minute, second, millisecond] = comp.as_slice() else {
            return None;
        };
        if let Some(offset) = self.hour_offset {
            if !(0..=12).contains(&hour) {
                return None;
            }
            hour = hour % 12 + offset;
        }
        let valid =
            is_hour(hour) && is_minute(minute) && is_second(second) && is_millisecond(millisecond);
        // A 24th hour is allowed if minutes, seconds and milliseconds are 0.
        if !valid && (hour != 24 || minute != 0 || second != 0 || millisecond != 0) {
            return None;
        }
        Some(((hour * 60 + minute) * 60 + second) * 1000 + millisecond)
    }
}

struct TimeZoneComposer {
    sign: i64,
    hour: i64,
    minute: i64,
}

impl Default for TimeZoneComposer {
    fn default() -> Self {
        Self {
            sign: NONE,
            hour: NONE,
            minute: NONE,
        }
    }
}

impl TimeZoneComposer {
    fn set(&mut self, offset_in_hours: i64) {
        self.sign = if offset_in_hours < 0 { -1 } else { 1 };
        self.hour = offset_in_hours * self.sign;
        self.minute = 0;
    }
    fn set_sign(&mut self, sign: i64) {
        self.sign = if sign < 0 { -1 } else { 1 };
    }
    fn is_expecting(&self, n: i64) -> bool {
        self.hour != NONE && self.minute == NONE && is_minute(n)
    }
    fn is_utc(&self) -> bool {
        self.hour == 0 && self.minute == 0
    }
    fn is_empty(&self) -> bool {
        self.hour == NONE
    }

    /// The offset from UTC in seconds, or `None` for the local zone; `Err` when out of range.
    fn write(&self) -> Result<Option<i64>, ()> {
        if self.sign == NONE {
            return Ok(None);
        }
        let hour = if self.hour == NONE { 0 } else { self.hour };
        let minute = if self.minute == NONE { 0 } else { self.minute };
        let total = hour * 3600 + minute * 60;
        if total > i64::from(i32::MAX >> 1) {
            return Err(());
        }
        Ok(Some(if self.sign < 0 { -total } else { total }))
    }
}

/// `ReadMilliseconds`: the first three significant digits of a numeral, by its length.
fn read_milliseconds(token: Token) -> i64 {
    let Token::Number { value, length } = token else {
        return 0;
    };
    match length {
        1 => value * 100,
        2 => value * 10,
        3 => value,
        _ => {
            let length = length.min(MAX_SIGNIFICANT_DIGITS);
            let mut factor = 1;
            for _ in 3..length {
                factor *= 10;
            }
            value / factor
        }
    }
}

/// `ParseES5DateTime`: the first token it leaves to the legacy parser, `EndOfInput` when it
/// read the whole text, `Invalid` when the text cannot be a date.
fn parse_es5(
    scanner: &mut Scanner,
    day: &mut DayComposer,
    time: &mut TimeComposer,
    tz: &mut TimeZoneComposer,
) -> Token {
    if scanner.peek().is_ascii_sign() {
        let sign_token = scanner.next();
        if !scanner.peek().is_fixed_length_number(6) {
            return sign_token;
        }
        let year = scanner.next().number();
        if sign_token.ascii_sign() < 0 && year == 0 {
            return sign_token;
        }
        day.add(sign_token.ascii_sign() * year);
    } else if scanner.peek().is_fixed_length_number(4) {
        day.add(scanner.next().number());
    } else {
        return scanner.next();
    }
    if scanner.skip_symbol(b'-') {
        if !scanner.peek().is_fixed_length_number(2) || !is_month(scanner.peek().number()) {
            return scanner.next();
        }
        day.add(scanner.next().number());
        if scanner.skip_symbol(b'-') {
            if !scanner.peek().is_fixed_length_number(2) || !is_day(scanner.peek().number()) {
                return scanner.next();
            }
            day.add(scanner.next().number());
        }
    }
    if scanner.peek().is_keyword_type(KeywordType::TimeSeparator) {
        scanner.next();
        if !scanner.peek().is_fixed_length_number(2) || !(0..=24).contains(&scanner.peek().number())
        {
            return Token::Invalid;
        }
        // 24:00[:00[.000]], and no other time starting with 24.
        let hour_is_24 = scanner.peek().number() == 24;
        time.add(scanner.next().number());
        if !scanner.skip_symbol(b':') {
            return Token::Invalid;
        }
        let rejects = |token: Token| {
            !token.is_fixed_length_number(2)
                || !is_minute(token.number())
                || (hour_is_24 && token.number() > 0)
        };
        if rejects(scanner.peek()) {
            return Token::Invalid;
        }
        time.add(scanner.next().number());
        if scanner.skip_symbol(b':') {
            if rejects(scanner.peek()) {
                return Token::Invalid;
            }
            time.add(scanner.next().number());
            if scanner.skip_symbol(b'.') {
                if !scanner.peek().is_number() || (hour_is_24 && scanner.peek().number() > 0) {
                    return Token::Invalid;
                }
                time.add(read_milliseconds(scanner.next()));
            }
        }
        if scanner.peek().is_keyword_z() {
            scanner.next();
            tz.set(0);
        } else if scanner.peek().is_ascii_sign() {
            tz.set_sign(scanner.next().ascii_sign());
            if scanner.peek().is_fixed_length_number(4) {
                // The hhmm extension.
                let hour_minute = scanner.next().number();
                let (hour, minute) = (hour_minute / 100, hour_minute % 100);
                if !is_hour(hour) || !is_minute(minute) {
                    return Token::Invalid;
                }
                tz.hour = hour;
                tz.minute = minute;
            } else {
                if !scanner.peek().is_fixed_length_number(2) || !is_hour(scanner.peek().number()) {
                    return Token::Invalid;
                }
                tz.hour = scanner.next().number();
                if !scanner.skip_symbol(b':') {
                    return Token::Invalid;
                }
                if !scanner.peek().is_fixed_length_number(2) || !is_minute(scanner.peek().number())
                {
                    return Token::Invalid;
                }
                tz.minute = scanner.next().number();
            }
        }
        if scanner.peek() != Token::EndOfInput {
            return Token::Invalid;
        }
    } else if scanner.peek() != Token::EndOfInput {
        return scanner.next();
    }
    // A date-only form is UTC; a date-time form with no offset is local.
    if tz.is_empty() && time.is_empty() {
        tz.set(0);
    }
    day.is_iso_date = true;
    Token::EndOfInput
}

/// Year, 0-based month and day; milliseconds into the day; the offset from UTC in seconds,
/// `None` for the local zone.
type Fields = ((i64, i64, i64), i64, Option<i64>);

/// `DateParser::Parse`: the composed fields, or `None` when the text is not a date.
fn parse_fields(text: &str) -> Option<Fields> {
    let mut scanner = Scanner::new(text);
    let mut day = DayComposer::default();
    let mut time = TimeComposer::default();
    let mut tz = TimeZoneComposer::default();
    let mut token = parse_es5(&mut scanner, &mut day, &mut time, &mut tz);
    if token == Token::Invalid {
        return None;
    }
    let mut has_read_number = !day.comp.is_empty();
    while token != Token::EndOfInput {
        match token {
            Token::Number { value: n, .. } => {
                has_read_number = true;
                if scanner.skip_symbol(b':') {
                    if scanner.skip_symbol(b':') {
                        if !time.is_empty() {
                            return None;
                        }
                        time.add(n);
                        time.add(0);
                    } else {
                        if !time.add(n) {
                            return None;
                        }
                        if scanner.peek().is_symbol(b'.') {
                            scanner.next();
                        }
                    }
                } else if scanner.skip_symbol(b'.') && time.is_expecting(n) {
                    time.add(n);
                    if !scanner.peek().is_number() {
                        return None;
                    }
                    let milliseconds = read_milliseconds(scanner.next());
                    if milliseconds < 0 {
                        return None;
                    }
                    time.add_final(milliseconds);
                } else if tz.is_expecting(n) {
                    tz.minute = n;
                } else if time.is_expecting(n) {
                    time.add_final(n);
                    // The time ends at the end, a space, "Z" or a sign.
                    let peek = scanner.peek();
                    if peek != Token::EndOfInput
                        && peek != Token::WhiteSpace
                        && !peek.is_keyword_z()
                        && !peek.is_ascii_sign()
                    {
                        return None;
                    }
                } else {
                    if !day.add(n) {
                        return None;
                    }
                    scanner.skip_symbol(b'-');
                }
            }
            Token::Keyword { kind, value, .. } => {
                if kind == KeywordType::AmPm && !time.is_empty() {
                    time.hour_offset = Some(value);
                } else if kind == KeywordType::MonthName {
                    day.named_month = Some(value);
                    scanner.skip_symbol(b'-');
                } else if kind == KeywordType::TimeZoneName && has_read_number {
                    tz.set(value);
                } else {
                    // A word after a number, or one running into a number, is garbage.
                    if has_read_number || scanner.peek().is_number() {
                        return None;
                    }
                }
            }
            _ if token.is_ascii_sign() && (tz.is_utc() || !time.is_empty()) => {
                // A UTC offset, only after UTC or a time.
                tz.set_sign(token.ascii_sign());
                let (n, length) = match scanner.peek() {
                    Token::Number { value, length } => {
                        scanner.next();
                        (value, length)
                    }
                    Token::Invalid
                    | Token::Unknown
                    | Token::EndOfInput
                    | Token::WhiteSpace
                    | Token::Symbol(_)
                    | Token::Keyword { .. } => (0, 0),
                };
                has_read_number = true;
                if scanner.peek().is_symbol(b':') {
                    tz.hour = n;
                    tz.minute = NONE;
                } else if length == 1 || length == 2 {
                    tz.hour = n;
                    tz.minute = 0;
                } else if length == 3 || length == 4 {
                    tz.hour = n / 100;
                    tz.minute = n % 100;
                } else {
                    return None;
                }
            }
            _ if (token.is_ascii_sign() || token.is_symbol(b')')) && has_read_number => {
                return None;
            }
            Token::Invalid
            | Token::Unknown
            | Token::EndOfInput
            | Token::WhiteSpace
            | Token::Symbol(_) => {}
        }
        token = scanner.next();
    }
    let date = day.write()?;
    let time = time.write()?;
    let offset = tz.write().ok()?;
    Some((date, time, offset))
}

/// `Date.parse(text)`, in epoch milliseconds, or `None` where it answers `NaN`. A form with no
/// zone is read as UTC (see the module's note).
pub fn parse_date(text: &str) -> Option<f64> {
    let ((year, month, day), time, offset) = parse_fields(text)?;
    // `MakeDay`: a month past December carries into the year, a day past the month's end into
    // the next month.
    let year = year + month.div_euclid(12);
    let month = month.rem_euclid(12);
    #[expect(
        clippy::cast_precision_loss,
        reason = "days within `TimeClip`'s range are exact in an f64, as `MakeDate` computes them"
    )]
    let days = (days_from_civil(year, month + 1, 1) + day - 1) as f64;
    #[expect(
        clippy::cast_precision_loss,
        reason = "milliseconds within `TimeClip`'s range are exact in an f64, as `MakeDate` computes them"
    )]
    let date = days * 86_400_000.0 + time as f64 - offset.unwrap_or(0) as f64 * 1000.0;
    // `TimeClip`.
    (date.abs() <= 8.64e15).then_some(date + 0.0)
}

#[cfg(test)]
mod tests {
    use super::{civil_from_days, iso_date, iso_instant, now_of, parse_date};

    #[test]
    fn it_writes_an_instant_as_to_iso_string_does() {
        for (ms, expected) in [
            (0.0, "1970-01-01T00:00:00.000Z"),
            (1_797_552_000_123.9, "2026-12-18T00:00:00.123Z"),
            (-1.0, "1969-12-31T23:59:59.999Z"),
            (253_402_300_800_000.0, "+010000-01-01T00:00:00.000Z"),
            (-62_198_755_200_000.0, "-000001-01-01T00:00:00.000Z"),
        ] {
            assert_eq!(iso_instant(ms), expected);
        }
    }

    #[test]
    fn it_reads_the_dates_date_parse_reads() {
        assert_eq!(parse_date("1970-01-01"), Some(0.0));
        assert_eq!(parse_date("2026-12-18"), Some(1_797_552_000_000.0));
        assert_eq!(parse_date("2026-12-18 10:00Z"), Some(1_797_588_000_000.0));
        assert_eq!(parse_date("Dec 18 2026"), Some(1_797_552_000_000.0));
        assert_eq!(parse_date("2026-12-18T24:30Z"), None);
        assert_eq!(parse_date("abc"), None);
        assert_eq!(civil_from_days(0), "1970-01-01");
        assert_eq!(civil_from_days(20_805), "2026-12-18");
        assert_eq!(iso_date(1_797_588_000_000.0), "2026-12-18");
        assert_eq!(now_of(None, 5.0), Ok(5.0));
        assert_eq!(now_of(Some(""), 5.0), Ok(5.0));
        assert_eq!(now_of(Some("7"), 5.0), Ok(7.0));
        assert_eq!(
            now_of(Some("abc"), 5.0).unwrap_err().to_string(),
            "ARCHITECTURE_NOW is \"abc\", which is not a date."
        );
    }
}
