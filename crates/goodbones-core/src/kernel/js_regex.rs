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

impl JsRegex {
    /// `new RegExp(source)`.
    pub fn new(source: &str) -> Result<Self, JsRegexError> {
        Self::with_flags(source, "")
    }

    /// `new RegExp(source, flags)`.
    pub fn with_flags(source: &str, flags: &str) -> Result<Self, JsRegexError> {
        Regex::with_flags(source, flags)
            .map(|regex| Self {
                source: source.to_owned(),
                flags: flags.to_owned(),
                regex,
            })
            .map_err(|error| JsRegexError {
                pattern: source.to_owned(),
                flags: flags.to_owned(),
                detail: error.to_string(),
            })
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
