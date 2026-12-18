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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Plain,
    Lookbehind,
}

#[doc(hidden)]
struct V8Scan {
    chars: Vec<char>,
    at: usize,
    groups: Vec<Group>,
    names: Vec<String>,
    references: Vec<String>,
}

impl V8Scan {
    fn new(source: &str) -> Self {
        Self {
            chars: source.chars().collect(),
            at: 0,
            groups: Vec::new(),
            names: Vec::new(),
            references: Vec::new(),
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
                        'k' if self.peek(0) == Some('<') => {
                            let name = self.name_until_close();
                            self.references.extend(name);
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
                '{' => match self.braced() {
                    Some((low, high)) => {
                        if let Some(error) = quantify(previous) {
                            return Some(error);
                        }
                        if high.is_some_and(|high| high < low) {
                            return Some("numbers out of order in {} quantifier");
                        }
                        if self.peek(0) == Some('?') {
                            self.at += 1;
                        }
                        previous = Previous::Unquantifiable;
                    }
                    None => {
                        self.at += 1;
                        previous = Previous::Quantifiable;
                    }
                },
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
        for (index, name) in self.names.iter().enumerate() {
            if self.names.iter().take(index).any(|earlier| earlier == name) {
                return Some("Duplicate capture group name");
            }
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

    /// After `\k`: the name up to `>`, consumed, or nothing if no `>` follows.
    fn name_until_close(&mut self) -> Option<String> {
        let rest: String = self.chars.iter().skip(self.at + 1).collect();
        let close = rest.find('>')?;
        let name: String = rest
            .chars()
            .take(rest.get(..close)?.chars().count())
            .collect();
        self.at += 1 + name.chars().count() + 1;
        Some(name)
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
                let mut name = String::new();
                while let Some(one) = self.peek(0).filter(|one| *one != '>') {
                    let valid = if name.is_empty() {
                        one.is_ascii_alphabetic() || one == '_' || one == '$'
                    } else {
                        one.is_ascii_alphanumeric() || one == '_' || one == '$'
                    };
                    if !valid {
                        return Some("Invalid capture group name");
                    }
                    name.push(one);
                    self.at += 1;
                }
                if name.is_empty() || self.peek(0) != Some('>') {
                    return Some("Invalid capture group name");
                }
                self.at += 1;
                self.names.push(name);
                self.groups.push(Group::Plain);
                None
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
                value = value.saturating_mul(10).saturating_add(u64::from(digit));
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
                && items.last().is_some_and(|last| last.is_some())
                && self.peek(1).is_some_and(|next| next != ']')
            {
                self.at += 1;
                let high = match self.class_atom() {
                    Ok(high) => high,
                    Err(error) => return Some(error),
                };
                if let (Some(Some(low)), Some(high)) = (items.last(), high)
                    && high < *low
                {
                    return Some("Range out of order in character class");
                }
                items.push(None);
                continue;
            }
            match self.class_atom() {
                Ok(value) => items.push(value),
                Err(error) => return Some(error),
            }
        }
        None
    }

    /// One class atom, consumed: its code point, or `None` for a class escape such as `\d`.
    fn class_atom(&mut self) -> Result<Option<u32>, &'static str> {
        let Some(one) = self.peek(0) else {
            return Err("Unterminated character class");
        };
        self.at += 1;
        if one != '\\' {
            return Ok(Some(u32::from(one)));
        }
        let Some(escaped) = self.peek(0) else {
            return Err("\\ at end of pattern");
        };
        self.at += 1;
        Ok(match escaped {
            'd' | 'D' | 'w' | 'W' | 's' | 'S' => None,
            'n' => Some(0x0a),
            't' => Some(0x09),
            'r' => Some(0x0d),
            'f' => Some(0x0c),
            'v' => Some(0x0b),
            'b' => Some(0x08),
            '0' => Some(0),
            'x' => self.hex(2).or(Some(u32::from('x'))),
            'u' => self.hex(4).or(Some(u32::from('u'))),
            other => Some(u32::from(other)),
        })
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
        Regex::with_flags(source, engine_flags.as_str())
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

    /// Every invalid source in `tests/fixtures/regex/errors.json`, which
    /// `scripts/rust-parity/dump-regex-errors.mjs` dumps from node, refused in V8's words.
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
