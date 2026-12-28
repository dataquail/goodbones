//! A regular expression over text of any length, which a file has and a name does not (ADR 7). It is
//! compiled by the `regex` crate, whose search takes time linear in the text whatever the pattern is,
//! where [`JsRegex`](crate::kernel::js_regex::JsRegex) backtracks. Look-around and back-references
//! are what that costs, and they are refused. The syntax is that crate's, and not JavaScript's.

use std::borrow::Cow;
use std::fmt;

use regex::{Captures, NoExpand, Regex, RegexBuilder};

/// The flags one may have, as they are written.
pub const FLAGS: &str = "ims";

/// What a compiled pattern may take, in bytes: a search costs up to its size for each character.
const SIZE_LIMIT: usize = 10 * (1 << 20);

#[derive(Clone)]
pub struct TextRegex {
    source: String,
    flags: String,
    regex: Regex,
}

/// A pattern that is not taken, and why, in a line.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("/{source_}/{flags}: {detail}")]
pub struct TextRegexError {
    pub source_: String,
    pub flags: String,
    pub detail: String,
}

/// The crate draws a syntax error over several lines, the last of which says what is wrong.
fn in_a_line(error: &regex::Error) -> String {
    let whole = error.to_string();
    let last = whole.lines().last().unwrap_or(&whole).trim();
    last.strip_prefix("error: ").unwrap_or(last).to_owned()
}

impl TextRegex {
    pub fn new(source: &str, flags: &str) -> Result<Self, TextRegexError> {
        let refused = |detail: String| TextRegexError {
            source_: source.to_owned(),
            flags: flags.to_owned(),
            detail,
        };
        if let Some(unknown) = flags.chars().find(|one| !FLAGS.contains(*one)) {
            return Err(refused(format!(
                "`{unknown}` is none of the flags i, m and s"
            )));
        }
        let regex = RegexBuilder::new(source)
            .case_insensitive(flags.contains('i'))
            .multi_line(flags.contains('m'))
            .dot_matches_new_line(flags.contains('s'))
            .size_limit(SIZE_LIMIT)
            .build()
            .map_err(|error| refused(in_a_line(&error)))?;
        Ok(Self {
            source: source.to_owned(),
            flags: flags.to_owned(),
            regex,
        })
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.regex.is_match(text)
    }

    /// The names of its groups, in the order they open.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        self.regex.capture_names().flatten()
    }

    /// The text with every match cut out.
    pub fn cut_from<'t>(&self, text: &'t str) -> Cow<'t, str> {
        self.regex.replace_all(text, NoExpand(""))
    }

    /// Every match, from left to right, none over another.
    pub fn each<'r, 't: 'r>(&'r self, text: &'t str) -> impl Iterator<Item = Found<'t>> + 'r {
        self.regex.captures_iter(text).map(Found)
    }
}

/// One match, by its named groups.
pub struct Found<'t>(Captures<'t>);

impl<'t> Found<'t> {
    /// What a group took, or `None` where it took no part.
    pub fn group(&self, name: &str) -> Option<&'t str> {
        self.0.name(name).map(|one| one.as_str())
    }
}

/// As it is written, between slashes.
impl fmt::Display for TextRegex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "/{}/{}", self.source, self.flags)
    }
}

impl fmt::Debug for TextRegex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::TextRegex;

    #[test]
    fn the_flags_are_the_three_and_the_caret_is_the_texts() {
        let is_match = |source: &str, flags: &str, text: &str| {
            TextRegex::new(source, flags).unwrap().is_match(text)
        };
        assert!(!is_match("^b", "", "a\nb"));
        assert!(is_match("^b", "m", "a\nb"));
        assert!(!is_match("B", "", "b") && is_match("B", "i", "b"));
        assert!(!is_match("a.b", "", "a\nb") && is_match("a.b", "s", "a\nb"));
        // As `char::is_whitespace` has it: a byte order mark is none, and it is one in JavaScript.
        assert!(is_match(r"^\s*x", "", "\u{85}\u{a0}\u{2028}x"));
        assert!(!is_match(r"^\s*x", "", "\u{feff}x"));
    }

    #[test]
    fn what_a_linear_search_cannot_do_is_refused_in_a_line() {
        let refused = |source: &str, flags: &str| {
            let said = TextRegex::new(source, flags).unwrap_err().to_string();
            assert!(!said.contains('\n'), "{said}");
            said
        };
        assert!(
            refused("a(?!b)", "")
                .ends_with("look-around, including look-ahead and look-behind, is not supported")
        );
        assert!(refused(r"(a)\1", "").contains("backreferences are not supported"));
        assert!(refused("(", "i").starts_with("/(/i: unclosed group"));
        assert!(refused("a", "g").contains("`g` is none of the flags"));
        assert!(refused(r"(\w{100}){100}", "").contains("size limit"));
    }

    #[test]
    fn the_matches_go_by_their_groups_and_can_be_cut() {
        let regex = TextRegex::new(r"(?<a>x)|(?<b>y)", "").unwrap();
        assert_eq!(regex.groups().collect::<Vec<_>>(), ["a", "b"]);
        let found: Vec<_> = regex
            .each("x-y")
            .map(|one| (one.group("a"), one.group("b"), one.group("c")))
            .collect();
        assert_eq!(found, [(Some("x"), None, None), (None, Some("y"), None)]);
        assert_eq!(regex.cut_from("ax$1by"), "a$1b");
    }

    /// Patterns that take a backtracking engine time beyond any bound, over a text of a megabyte.
    #[test]
    fn a_search_takes_time_linear_in_the_text() {
        let text = format!("{}!", "a".repeat(1_000_000));
        for source in ["^(a+)+$", "^(a|a)*$", "(a*)*b", "^(a|aa)+$"] {
            let regex = TextRegex::new(source, "").unwrap();
            let began = Instant::now();
            assert!(!regex.is_match(&text), "{source}");
            assert!(began.elapsed() < Duration::from_secs(20), "{source}");
        }
    }
}
