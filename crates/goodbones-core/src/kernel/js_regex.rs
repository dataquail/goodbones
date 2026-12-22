//! A JavaScript regular expression. The manifest's patterns are JS regex sources (`$n`
//! back-references in lowered rules, a user's `regex:` naming, a scope's `files`,
//! `ignoreUnresolved`), and the TypeScript engine compiles them with `new RegExp(source)`. They
//! are compiled here with `regress`, an ECMAScript engine, so they mean what they mean there.

use std::fmt;

use regress::Regex;

/// A compiled JS regex that keeps its source, which is what the lowered policy prints.
#[derive(Clone)]
pub struct JsRegex {
    source: String,
    flags: String,
    regex: Regex,
}

/// A source that does not compile.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("Invalid regular expression: /{pattern}/{flags}: {detail}")]
pub struct JsRegexError {
    pub pattern: String,
    pub flags: String,
    pub detail: String,
}

/// V8's account of a source it refuses (non-unicode mode, Annex B), found by walking the source
/// as V8's parser does and naming the first error it meets. regress's messages are not
/// one-to-one with V8's, and regress accepts some sources V8 refuses, so this walk runs first;
/// regress's own message is left only for an error the walk does not know.
/// What the atom before a quantifier was, as far as quantifying it goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Previous {
    /// Nothing, an assertion, or a quantifier: `Nothing to repeat`.
    Unquantifiable,
    /// A lookbehind: `Invalid quantifier`.
    Lookbehind,
    Quantifiable,
}

#[derive(Clone, PartialEq, Eq)]
enum Group {
    Plain,
    Lookbehind,
    /// A named capture: V8 records its name, and refuses a duplicate, when the group closes.
    Named(String),
}

/// V8's `kInfinity`: a bound past it is read as it.
const MAX_BOUND: u64 = 2_147_483_647;

#[doc(hidden)]
struct V8Scan {
    chars: Vec<char>,
    at: usize,
    groups: Vec<Group>,
    names: Vec<String>,
    references: Vec<String>,
    /// Whether the source holds a named group anywhere, which makes `\k` a reference.
    has_named: bool,
}

impl V8Scan {
    fn new(source: &str) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let has_named = has_named_captures(&chars);
        Self {
            chars,
            at: 0,
            groups: Vec::new(),
            names: Vec::new(),
            references: Vec::new(),
            has_named,
        }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn first_error(mut self) -> Option<&'static str> {
        let mut previous = Previous::Unquantifiable;
        while let Some(one) = self.peek(0) {
            match one {
                '\\' => {
                    let Some(next) = self.peek(1) else {
                        return Some("\\ at end of pattern");
                    };
                    self.at += 2;
                    previous = match next {
                        'b' | 'B' => Previous::Unquantifiable,
                        'k' if self.has_named => {
                            if self.peek(0) != Some('<') {
                                return Some("Invalid named reference");
                            }
                            self.at += 1;
                            match self.group_name() {
                                Ok(name) => self.references.push(name),
                                Err(error) => return Some(error),
                            }
                            Previous::Quantifiable
                        }
                        _ => Previous::Quantifiable,
                    };
                }
                '[' => {
                    if let Some(error) = self.class() {
                        return Some(error);
                    }
                    previous = Previous::Quantifiable;
                }
                '(' => {
                    if let Some(error) = self.open_group() {
                        return Some(error);
                    }
                    previous = Previous::Unquantifiable;
                }
                ')' => {
                    let Some(group) = self.groups.pop() else {
                        return Some("Unmatched ')'");
                    };
                    self.at += 1;
                    previous = match group {
                        Group::Plain => Previous::Quantifiable,
                        Group::Lookbehind => Previous::Lookbehind,
                        Group::Named(name) => {
                            if self.names.contains(&name) {
                                return Some("Duplicate capture group name");
                            }
                            self.names.push(name);
                            Previous::Quantifiable
                        }
                    };
                }
                '*' | '+' | '?' => {
                    if let Some(error) = quantify(previous) {
                        return Some(error);
                    }
                    self.at += 1;
                    if self.peek(0) == Some('?') {
                        self.at += 1;
                    }
                    previous = Previous::Unquantifiable;
                }
                '{' => {
                    if let Some((low, high)) = self.braced() {
                        // V8's order: nothing to repeat, then the bounds, then a lookbehind.
                        if previous == Previous::Unquantifiable {
                            return Some("Nothing to repeat");
                        }
                        if high.is_some_and(|high| high < low) {
                            return Some("numbers out of order in {} quantifier");
                        }
                        if let Some(error) = quantify(previous) {
                            return Some(error);
                        }
                        if self.peek(0) == Some('?') {
                            self.at += 1;
                        }
                        previous = Previous::Unquantifiable;
                    } else {
                        self.at += 1;
                        previous = Previous::Quantifiable;
                    }
                }
                '^' | '$' | '|' => {
                    self.at += 1;
                    previous = Previous::Unquantifiable;
                }
                _ => {
                    self.at += 1;
                    previous = Previous::Quantifiable;
                }
            }
        }
        if !self.groups.is_empty() {
            return Some("Unterminated group");
        }
        if !self.names.is_empty()
            && self
                .references
                .iter()
                .any(|reference| !self.names.contains(reference))
        {
            return Some("Invalid named capture referenced");
        }
        None
    }

    /// A group name after `<`, through its `>`, as V8 reads one: `\u` escapes decoded (a
    /// surrogate pair as one), the first character `ID_Start`, `$` or `_`, the rest
    /// `ID_Continue`, `$`, ZWNJ or ZWJ.
    fn group_name(&mut self) -> Result<String, &'static str> {
        let mut name = String::new();
        loop {
            let Some(one) = self.peek(0) else {
                return Err("Invalid capture group name");
            };
            self.at += 1;
            if one == '>' {
                return if name.is_empty() {
                    Err("Invalid capture group name")
                } else {
                    Ok(name)
                };
            }
            let code = if one == '\\' {
                if self.peek(0) != Some('u') {
                    return Err("Invalid capture group name");
                }
                self.at += 1;
                self.unicode_escape().ok_or("Invalid Unicode escape")?
            } else {
                u32::from(one)
            };
            let valid = char::from_u32(code).is_some_and(|one| {
                if name.is_empty() {
                    one == '$' || one == '_' || unicode_ident::is_xid_start(one)
                } else {
                    one == '$'
                        || one == '\u{200c}'
                        || one == '\u{200d}'
                        || unicode_ident::is_xid_continue(one)
                }
            });
            match char::from_u32(code) {
                Some(one) if valid => name.push(one),
                _ => return Err("Invalid capture group name"),
            }
        }
    }

    /// After `\u` in a group name: `{hex}` up to U+10FFFF, or four hex digits, a high surrogate
    /// joined with a `\u` low surrogate that follows it.
    fn unicode_escape(&mut self) -> Option<u32> {
        if self.peek(0) == Some('{') {
            self.at += 1;
            let mut value: u32 = 0;
            let mut digits = 0;
            while let Some(digit) = self.peek(0).and_then(|one| one.to_digit(16)) {
                value = value.saturating_mul(16).saturating_add(digit);
                digits += 1;
                self.at += 1;
            }
            if digits == 0 || value > 0x10_ffff || self.peek(0) != Some('}') {
                return None;
            }
            self.at += 1;
            return Some(value);
        }
        let high = self.hex(4)?;
        if (0xd800..0xdc00).contains(&high)
            && self.peek(0) == Some('\\')
            && self.peek(1) == Some('u')
        {
            let back = self.at;
            self.at += 2;
            match self.hex(4) {
                Some(low) if (0xdc00..0xe000).contains(&low) => {
                    return Some(0x10000 + ((high - 0xd800) << 10) + (low - 0xdc00));
                }
                _ => self.at = back,
            }
        }
        Some(high)
    }

    /// `(`, `(?:`, `(?=`, `(?!`, `(?<=`, `(?<!` or `(?<name>`.
    fn open_group(&mut self) -> Option<&'static str> {
        self.at += 1;
        if self.peek(0) != Some('?') {
            self.groups.push(Group::Plain);
            return None;
        }
        match (self.peek(1), self.peek(2)) {
            (Some(':' | '=' | '!'), _) => {
                self.at += 2;
                self.groups.push(Group::Plain);
                None
            }
            (Some('<'), Some('=' | '!')) => {
                self.at += 3;
                self.groups.push(Group::Lookbehind);
                None
            }
            (Some('<'), _) => {
                self.at += 2;
                match self.group_name() {
                    Ok(name) => {
                        self.groups.push(Group::Named(name));
                        None
                    }
                    Err(error) => Some(error),
                }
            }
            _ => Some("Invalid group"),
        }
    }

    /// `{n}`, `{n,}` or `{n,m}` at the cursor, consumed; anything else is a literal `{`.
    fn braced(&mut self) -> Option<(u64, Option<u64>)> {
        let mut at = self.at + 1;
        let digits = |at: &mut usize| -> Option<u64> {
            let start = *at;
            let mut value: u64 = 0;
            while let Some(digit) = self.chars.get(*at).and_then(|one| one.to_digit(10)) {
                value = value
                    .saturating_mul(10)
                    .saturating_add(u64::from(digit))
                    .min(MAX_BOUND);
                *at += 1;
            }
            (*at > start).then_some(value)
        };
        let low = digits(&mut at)?;
        let high = if self.chars.get(at) == Some(&',') {
            at += 1;
            digits(&mut at)
        } else {
            Some(low)
        };
        if self.chars.get(at) != Some(&'}') {
            return None;
        }
        self.at = at + 1;
        Some((low, high))
    }

    /// A character class, consumed; the error V8 gives inside it, if any.
    fn class(&mut self) -> Option<&'static str> {
        self.at += 1;
        if self.peek(0) == Some('^') {
            self.at += 1;
        }
        let mut items: Vec<Option<u32>> = Vec::new();
        loop {
            let Some(one) = self.peek(0) else {
                return Some("Unterminated character class");
            };
            if one == ']' {
                self.at += 1;
                break;
            }
            if one == '-'
                && items.last().is_some_and(Option::is_some)
                && self.peek(1).is_some_and(|next| next != ']')
            {
                self.at += 1;
                let (high, trailing) = match self.class_atom() {
                    Ok(high) => high,
                    Err(error) => return Some(error),
                };
                if let (Some(Some(low)), Some(high)) = (items.last(), high)
                    && high < *low
                {
                    return Some("Range out of order in character class");
                }
                items.push(None);
                items.extend(trailing.map(Some));
                continue;
            }
            match self.class_atom() {
                Ok((value, trailing)) => {
                    items.push(value);
                    items.extend(trailing.map(Some));
                }
                Err(error) => return Some(error),
            }
        }
        None
    }

    /// One class atom, consumed: its UTF-16 code unit, or `None` for a class escape such as
    /// `\d`; and, for a character past U+FFFF, its low surrogate, which V8 reads as the next atom.
    fn class_atom(&mut self) -> Result<(Option<u32>, Option<u32>), &'static str> {
        let Some(one) = self.peek(0) else {
            return Err("Unterminated character class");
        };
        self.at += 1;
        if one != '\\' {
            let mut units = [0_u16; 2];
            let units = one.encode_utf16(&mut units);
            return Ok((
                units.first().map(|unit| u32::from(*unit)),
                units.get(1).map(|unit| u32::from(*unit)),
            ));
        }
        let Some(escaped) = self.peek(0) else {
            return Err("\\ at end of pattern");
        };
        self.at += 1;
        let value = match escaped {
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => None,
            'n' => Some(0x0a),
            't' => Some(0x09),
            'r' => Some(0x0d),
            'f' => Some(0x0c),
            'v' => Some(0x0b),
            'b' => Some(0x08),
            'k' if self.has_named => return Err("Invalid escape"),
            // Annex B: `\cX` for a letter, digit or `_` in a class; otherwise a literal `\`.
            'c' => {
                if let Some(letter) = self
                    .peek(0)
                    .filter(|one| one.is_ascii_alphanumeric() || *one == '_')
                {
                    self.at += 1;
                    Some(u32::from(letter) % 32)
                } else {
                    self.at -= 1;
                    Some(u32::from('\\'))
                }
            }
            // Annex B: a legacy octal escape, of three digits only while it stays below 0o400.
            '0'..='7' => {
                let mut value = escaped.to_digit(8).unwrap_or(0);
                if let Some(digit) = self.peek(0).and_then(|one| one.to_digit(8)) {
                    value = value * 8 + digit;
                    self.at += 1;
                    if value < 0o40
                        && let Some(digit) = self.peek(0).and_then(|one| one.to_digit(8))
                    {
                        value = value * 8 + digit;
                        self.at += 1;
                    }
                }
                Some(value)
            }
            'x' => self.hex(2).or(Some(u32::from('x'))),
            'u' => self.hex(4).or(Some(u32::from('u'))),
            other => {
                let mut units = [0_u16; 2];
                let units = other.encode_utf16(&mut units);
                return Ok((
                    units.first().map(|unit| u32::from(*unit)),
                    units.get(1).map(|unit| u32::from(*unit)),
                ));
            }
        };
        Ok((value, None))
    }

    fn hex(&mut self, count: usize) -> Option<u32> {
        let digits: String = self.chars.iter().skip(self.at).take(count).collect();
        if digits.chars().count() != count || !digits.chars().all(|one| one.is_ascii_hexdigit()) {
            return None;
        }
        self.at += count;
        u32::from_str_radix(&digits, 16).ok()
    }
}

/// V8's scan for a named group, which decides whether `\k` is a reference: escapes and classes
/// are skipped, and `(?<` not followed by `=` or `!` is one.
fn has_named_captures(chars: &[char]) -> bool {
    let mut at = 0;
    let mut in_class = false;
    while let Some(one) = chars.get(at) {
        match one {
            '\\' => at += 1,
            '[' => in_class = true,
            ']' => in_class = false,
            '(' if !in_class
                && chars.get(at + 1) == Some(&'?')
                && chars.get(at + 2) == Some(&'<')
                && !matches!(chars.get(at + 3), Some('=' | '!')) =>
            {
                return true;
            }
            _ => {}
        }
        at += 1;
    }
    false
}

/// The source with every `{n,m}` bound past 2^31-1 written as 2^31-1, which is how V8 reads
/// it; regress refuses such a bound instead.
fn clamped_bounds(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    let mut in_class = false;
    while let Some(&one) = chars.get(at) {
        match one {
            '\\' => {
                out.push(one);
                out.extend(chars.get(at + 1));
                at += 2;
                continue;
            }
            '[' => in_class = true,
            ']' => in_class = false,
            '{' if !in_class => {
                let mut end = at + 1;
                while chars
                    .get(end)
                    .is_some_and(|next| next.is_ascii_digit() || *next == ',')
                {
                    end += 1;
                }
                if chars.get(end) == Some(&'}') && end > at + 1 {
                    let inside: String = chars.iter().skip(at + 1).take(end - at - 1).collect();
                    let bounds: Vec<String> = inside
                        .split(',')
                        .map(|digits| {
                            if digits.is_empty() {
                                String::new()
                            } else {
                                digits
                                    .chars()
                                    .filter_map(|digit| digit.to_digit(10))
                                    .fold(0_u64, |total, digit| {
                                        total
                                            .saturating_mul(10)
                                            .saturating_add(u64::from(digit))
                                            .min(MAX_BOUND)
                                    })
                                    .to_string()
                            }
                        })
                        .collect();
                    out.push('{');
                    out.push_str(&bounds.join(","));
                    out.push('}');
                    at = end + 1;
                    continue;
                }
            }
            _ => {}
        }
        out.push(one);
        at += 1;
    }
    out
}

fn quantify(previous: Previous) -> Option<&'static str> {
    match previous {
        Previous::Unquantifiable => Some("Nothing to repeat"),
        Previous::Lookbehind => Some("Invalid quantifier"),
        Previous::Quantifiable => None,
    }
}

impl JsRegex {
    /// `new RegExp(source)`.
    pub fn new(source: &str) -> Result<Self, JsRegexError> {
        Self::with_flags(source, "")
    }

    /// `new RegExp(source, flags)`.
    pub fn with_flags(source: &str, flags: &str) -> Result<Self, JsRegexError> {
        let refused = |detail: String| JsRegexError {
            pattern: source.to_owned(),
            flags: flags.to_owned(),
            detail,
        };
        // V8's walk first: regress accepts some sources V8 refuses (`\b+`).
        if let Some(detail) = V8Scan::new(source).first_error() {
            return Err(refused(detail.to_owned()));
        }
        // `d` only asks for match indices, which every match here carries; regress does not
        // take it.
        let engine_flags: String = flags.chars().filter(|one| *one != 'd').collect();
        Regex::with_flags(&clamped_bounds(source), engine_flags.as_str())
            .map(|regex| Self {
                source: source.to_owned(),
                flags: flags.to_owned(),
                regex,
            })
            .map_err(|error| refused(error.to_string()))
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn flags(&self) -> &str {
        &self.flags
    }

    /// `regex.source`: the pattern as a regex literal would hold it. V8 escapes a `/` outside a
    /// class and writes a line terminator as its escape.
    pub fn literal_source(&self) -> String {
        if self.source.is_empty() {
            return "(?:)".to_owned();
        }
        let mut out = String::with_capacity(self.source.len());
        let (mut escaped, mut in_class) = (false, false);
        for one in self.source.chars() {
            let written = match one {
                '/' if !in_class => Some("/"),
                '\n' => Some("n"),
                '\r' => Some("r"),
                '\u{2028}' => Some("u2028"),
                '\u{2029}' => Some("u2029"),
                _ => None,
            };
            if let Some(written) = written {
                if !escaped {
                    out.push('\\');
                }
                out.push_str(written);
            } else {
                out.push(one);
            }
            if !escaped {
                in_class = match one {
                    '[' => true,
                    ']' => false,
                    _ => in_class,
                };
            }
            escaped = one == '\\' && !escaped;
        }
        out
    }

    /// `regex.test(text)`, for a regex without the `g` or `y` flag.
    pub fn test(&self, text: &str) -> bool {
        self.regex.find(text).is_some()
    }

    /// The byte range group `group` matched in the first match, as `exec` with the `d` flag
    /// reports it in `indices`.
    pub fn group_range(&self, text: &str, group: usize) -> Option<std::ops::Range<usize>> {
        let found = self.regex.find(text)?;
        if group == 0 {
            return Some(found.range());
        }
        found.groups().nth(group).flatten()
    }

    /// `regex.exec(text)`: the whole match and each group, `None` for a group that took no part.
    pub fn exec(&self, text: &str) -> Option<Vec<Option<String>>> {
        let found = self.regex.find(text)?;
        let mut groups = Vec::with_capacity(found.captures.len() + 1);
        groups.push(text.get(found.range()).map(ToOwned::to_owned));
        for group in found.groups().skip(1) {
            groups.push(
                group
                    .and_then(|range| text.get(range))
                    .map(ToOwned::to_owned),
            );
        }
        Some(groups)
    }
}

impl JsRegex {
    /// `regex.exec(text)?.groups`: each named group by name, in the order the pattern declares
    /// them, `None` for one that took no part. `None` when the regex does not match; an empty
    /// map when it matches and names no group (where JavaScript answers `undefined`).
    pub fn exec_named(&self, text: &str) -> Option<Vec<(String, Option<String>)>> {
        let found = self.regex.find(text)?;
        Some(
            found
                .named_groups()
                .map(|(name, range)| {
                    (
                        name.to_owned(),
                        range
                            .and_then(|range| text.get(range))
                            .map(ToOwned::to_owned),
                    )
                })
                .collect(),
        )
    }
}

impl fmt::Debug for JsRegex {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "/{}/{}", self.source, self.flags)
    }
}

impl PartialEq for JsRegex {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.flags == other.flags
    }
}

impl Eq for JsRegex {}

impl serde::Serialize for JsRegex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.source)
    }
}

impl<'de> serde::Deserialize<'de> for JsRegex {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let source = String::deserialize(deserializer)?;
        Self::new(&source).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::JsRegex;

    #[test]
    fn a_source_reads_as_a_literal_would_hold_it() {
        // What `new RegExp(source).source` answers in Node.
        for (source, expected) in [
            ("", "(?:)"),
            ("a/b", "a\\/b"),
            ("a\\/b", "a\\/b"),
            ("\\\\/", "\\\\\\/"),
            ("[^/]*/x", "[^/]*\\/x"),
            ("[\\]/]/", "[\\]/]\\/"),
            ("[[]/", "[[]\\/"),
            ("\n", "\\n"),
            ("\\\n", "\\n"),
            ("[\r\u{2028}]", "[\\r\\u2028]"),
        ] {
            let regex = JsRegex::new(source).unwrap();
            assert_eq!(regex.literal_source(), expected, "{source:?}");
        }
    }

    #[test]
    fn matches_as_javascript_does() {
        let regex = JsRegex::new(r"^packages/([^/]+)/src(/.*)?$").unwrap();
        assert!(regex.test("packages/core/src"));
        assert_eq!(
            regex.exec("packages/core/src/a.ts").unwrap(),
            vec![
                Some("packages/core/src/a.ts".to_owned()),
                Some("core".to_owned()),
                Some("/a.ts".to_owned())
            ]
        );
        assert_eq!(regex.exec("packages/core/src").unwrap()[2], None);
        assert!(JsRegex::new(r"\.d\.ts$").unwrap().test("x.d.ts"));
        assert!(JsRegex::new("(").is_err());
    }
}

#[cfg(test)]
mod v8_errors {
    use super::JsRegex;

    /// Every source in `tests/fixtures/regex/errors.json`, refused in V8's words, or
    /// compiled where V8 compiles it. The table is frozen: Node wrote it, so no run of this engine
    /// rewrites it. A new row is Node's answer, written by hand.
    #[test]
    fn refuses_as_v8_does() {
        let table: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/regex/errors.json")).unwrap();
        let mut differ = Vec::new();
        for case in table.as_array().unwrap() {
            let (pattern, flags) = (
                case["pattern"].as_str().unwrap(),
                case["flags"].as_str().unwrap(),
            );
            let message = match JsRegex::with_flags(pattern, flags) {
                Ok(_) => "compiled".to_owned(),
                Err(error) => error.to_string(),
            };
            if message != case["message"].as_str().unwrap() {
                differ.push(format!(
                    "{pattern:?}/{flags}: rust {message:?} | v8 {:?}",
                    case["message"]
                ));
            }
        }
        assert!(differ.is_empty(), "{}", differ.join("\n"));
    }

    #[test]
    fn compiles_what_v8_compiles_in_annex_b() {
        for source in [
            "(?=a){2}", "a{", "]", "x{1,", "\\k<a>", "a{,5}", "[a-\\d]", "[\\d-z]",
        ] {
            assert!(JsRegex::new(source).is_ok(), "{source}");
        }
    }
}
