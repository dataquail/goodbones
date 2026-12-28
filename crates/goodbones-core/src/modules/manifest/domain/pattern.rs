//! A lowered pattern that may name what another pattern captured: `$n` is group `n`, up to 9, and
//! `${n}` any group, which `${n|filter}` puts through a filter. An escaped `$`, and one in a class,
//! is a character.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::kernel::js_regex::{JsRegex, JsRegexError};
use crate::kernel::text_regex::{TextRegex, TextRegexError};
use crate::modules::manifest::domain::filters::apply;

/// What a pattern captured: group 0 is all of it.
pub type Captures = Vec<Option<String>>;

/// Group `n` as a lowered pattern writes it.
pub fn group_reference(group: usize, filter: Option<&str>) -> String {
    match filter {
        Some(filter) => format!("${{{group}|{filter}}}"),
        None if group > 9 => format!("${{{group}}}"),
        None => format!("${group}"),
    }
}

/// One piece of a pattern.
enum Piece<'p> {
    Text(&'p str),
    Group {
        written: &'p str,
        group: usize,
        filter: Option<&'p str>,
    },
}

/// The length of a class that opens at the start of `text`, or of all of it where none closes.
pub fn class_length(text: &str) -> usize {
    let mut is_escaped = false;
    for (at, one) in text.char_indices().skip(1) {
        match one {
            _ if is_escaped => is_escaped = false,
            '\\' => is_escaped = true,
            ']' => return at + 1,
            _ => {}
        }
    }
    text.len()
}

/// The group that `text`, which begins with a `$`, refers to, and how long that is.
fn reference_at(text: &str) -> Option<(usize, usize, Option<&str>)> {
    let rest = text.strip_prefix('$')?;
    if let Some(digit) = rest.chars().next().and_then(|one| one.to_digit(10)) {
        return (digit > 0).then_some((2, digit as usize, None));
    }
    let (inside, _) = rest.strip_prefix('{')?.split_once('}')?;
    let (group, filter) = match inside.split_once('|') {
        Some((group, filter)) => (group, Some(filter)),
        None => (inside, None),
    };
    Some((inside.len() + 3, group.parse().ok()?, filter))
}

fn pieces(source: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut from = 0;
    let mut at = 0;
    while let Some(rest) = source.get(at..).filter(|rest| !rest.is_empty()) {
        let first = rest.chars().next().unwrap_or_default();
        let taken = match first {
            '\\' => 1 + rest.chars().nth(1).map_or(0, char::len_utf8),
            '[' => class_length(rest),
            '$' => {
                if let Some((length, group, filter)) = reference_at(rest) {
                    out.push(Piece::Text(source.get(from..at).unwrap_or_default()));
                    out.push(Piece::Group {
                        written: rest.get(..length).unwrap_or_default(),
                        group,
                        filter,
                    });
                    from = at + length;
                    length
                } else {
                    1
                }
            }
            _ => first.len_utf8(),
        };
        at += taken;
    }
    out.push(Piece::Text(source.get(from..).unwrap_or_default()));
    out
}

/// A capture is data, not pattern syntax: every metacharacter in it is escaped.
fn escape_capture(capture: &str, out: &mut String) {
    for one in capture.chars() {
        if ".*+?^${}()|[]\\".contains(one) {
            out.push('\\');
        }
        out.push(one);
    }
}

fn filled(source: &str, value: &dyn Fn(usize) -> Option<String>) -> String {
    let mut out = String::new();
    for piece in pieces(source) {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Group {
                written,
                group,
                filter,
            } => match value(group) {
                Some(value) => {
                    let value = filter.map_or_else(|| value.clone(), |one| apply(one, &value));
                    escape_capture(&value, &mut out);
                }
                None => out.push_str(written),
            },
        }
    }
    out
}

/// The pattern with what was captured in it. A group that holds nothing stays as it is written.
pub fn substitute(source: &str, captures: &[Option<String>]) -> String {
    filled(source, &|group| captures.get(group).cloned().flatten())
}

/// The pattern with a letter for each group, which compiles where the pattern will.
pub fn placeholder(source: &str) -> String {
    filled(source, &|_| Some("x".to_owned()))
}

thread_local! {
    /// Filled patterns, compiled once for each source. One that does not compile is `None`.
    static FILLED: RefCell<HashMap<String, Option<JsRegex>>> = RefCell::new(HashMap::new());
}

thread_local! {
    /// The same for a text of any length.
    static OVER_TEXTS: RefCell<HashMap<String, Option<TextRegex>>> = RefCell::new(HashMap::new());
}

/// A pattern of a glob, for a text of any length, in which a `**` takes a line end as well. What the
/// syntax of that engine gives a meaning in a class, and JavaScript's none, is escaped there.
fn over_texts(source: &str) -> Result<TextRegex, TextRegexError> {
    let mut out = String::with_capacity(source.len());
    // Of the class that is open, how much is left.
    let mut of_class = 0;
    let mut is_escaped = false;
    for (at, one) in source.char_indices() {
        if of_class > 0 {
            if "[&~".contains(one) {
                out.push('\\');
            }
            of_class -= one.len_utf8();
        } else if one == '[' && !is_escaped {
            of_class = class_length(source.get(at..).unwrap_or_default()) - 1;
        }
        is_escaped = one == '\\' && !is_escaped;
        out.push(one);
    }
    TextRegex::new(&out, "s")
}

/// Whether a pattern, filled, matches `value`. The cache is skipped, never panicked on, if it is
/// somehow already borrowed.
pub fn matches_source(source: &str, captures: &[Option<String>], value: &str) -> bool {
    let source = substitute(source, captures);
    FILLED.with(|cache| match cache.try_borrow_mut() {
        Ok(mut cache) => cache
            .entry(source)
            .or_insert_with_key(|key| JsRegex::new(key).ok())
            .as_ref()
            .is_some_and(|compiled| compiled.test(value)),
        Err(_) => JsRegex::new(&source).is_ok_and(|compiled| compiled.test(value)),
    })
}

/// A lowered pattern: compiled at load where it names no group, and for each value of its groups
/// where it does.
#[derive(Debug, Clone)]
pub struct Pattern {
    source: String,
    compiled: Option<JsRegex>,
}

impl Pattern {
    pub fn new(source: &str) -> Result<Self, JsRegexError> {
        let names_a_group = pieces(source)
            .iter()
            .any(|one| matches!(one, Piece::Group { .. }));
        let compiled = if names_a_group {
            JsRegex::new(&placeholder(source))?;
            None
        } else {
            Some(JsRegex::new(source)?)
        };
        Ok(Self {
            source: source.to_owned(),
            compiled,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The source with what was captured in it: two that are filled alike match alike.
    pub fn filled(&self, captures: &[Option<String>]) -> String {
        substitute(&self.source, captures)
    }

    pub fn matches(&self, captures: &[Option<String>], value: &str) -> bool {
        match &self.compiled {
            Some(compiled) => compiled.test(value),
            None => matches_source(&self.source, captures, value),
        }
    }
}

impl Pattern {
    /// Whether it can be asked of a text.
    pub fn may_be_over_texts(&self) -> Result<(), TextRegexError> {
        over_texts(&placeholder(&self.source)).map(|_| ())
    }

    /// As `matches`, in time linear in `text`, which a name found in a string may be all of.
    pub fn matches_text(&self, captures: &[Option<String>], text: &str) -> bool {
        let source = match &self.compiled {
            Some(_) => Cow::Borrowed(self.source.as_str()),
            None => Cow::Owned(self.filled(captures)),
        };
        let is_match = |one: &TextRegex| one.is_match(text);
        OVER_TEXTS.with(|cache| {
            let Ok(mut cache) = cache.try_borrow_mut() else {
                return over_texts(&source).is_ok_and(|one| is_match(&one));
            };
            if let Some(known) = cache.get(source.as_ref()) {
                return known.as_ref().is_some_and(is_match);
            }
            let compiled = over_texts(&source).ok();
            let answer = compiled.as_ref().is_some_and(is_match);
            cache.insert(source.into_owned(), compiled);
            answer
        })
    }
}

impl From<JsRegex> for Pattern {
    fn from(compiled: JsRegex) -> Self {
        Self {
            source: compiled.source().to_owned(),
            compiled: Some(compiled),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(values: &[&str]) -> Captures {
        std::iter::once("")
            .chain(values.iter().copied())
            .map(|one| Some(one.to_owned()))
            .collect()
    }

    #[test]
    fn fills_groups_and_leaves_the_rest() {
        let captures = held(&["a.b", "todo_item"]);
        for (source, expected) in [
            ("^$1/x$", "^a\\.b/x$"),
            ("$12", "a\\.b2"),
            ("${2|pascal}Root$", "TodoItemRoot$"),
            ("${2|todo_item=x}", "x"),
            ("$3|$0|$", "$3|$0|$"),
            ("\\$1[$1][^\\]$1]", "\\$1[$1][^\\]$1]"),
            ("\\\\$1", "\\\\a\\.b"),
            ("[$1", "[$1"),
            ("é$1é", "éa\\.bé"),
        ] {
            assert_eq!(substitute(source, &captures), expected, "{source}");
        }
    }

    #[test]
    fn a_group_past_the_ninth() {
        let captures = held(&["a", "b", "c", "d", "e", "f", "g", "h", "i", "j"]);
        assert_eq!(group_reference(10, None), "${10}");
        assert_eq!(substitute("${10}$10", &captures), "ja0");
    }

    /// The two engines have to agree on a glob, but for a `**` over a line end. A brace is only ever in
    /// what a capture holds: one in a glob is refused.
    #[test]
    fn a_text_is_matched_as_a_name_is() {
        let captures = held(&["a.b", "todo_item", "{}*?"]);
        let sources = [
            "^[^/]*a[^/]*$",
            "^.*/x$",
            "^x(/.*)?$",
            "^[^/]$",
            "^[a-c.$^-][^x]$",
            "^a[[]b]$",
            "^[^[]$",
            "^[[-a&&~~]\\[[^&]*$",
            "^\\.\\+\\(\\)\\|\\[\\]\\\\\\$\\^$",
            "^$1$",
            "^${2|pascal}[^/]*$",
            "^$3\"#&~- <>$",
        ];
        let texts = [
            "",
            "a",
            "ba",
            "a/a",
            "/x",
            "b/x",
            "x",
            "x/",
            "x/y/z",
            "é",
            "\u{1f600}",
            "\u{1f600}a",
            "b.",
            "$y",
            "^x",
            "a.b",
            "axb",
            "TodoItemRoot",
            ".+()|[]\\$^",
            "{}*?\"#&~- <>",
            "\n",
            "a\nb",
            "a[b]",
            "[",
            "[[",
            "&[~",
            "~[&",
            "^[x",
            "`[",
        ];
        for source in sources {
            let pattern = Pattern::new(source).unwrap();
            pattern.may_be_over_texts().unwrap();
            for text in texts {
                assert_eq!(
                    pattern.matches_text(&captures, text),
                    pattern.matches(&captures, text),
                    "{source} {text:?}"
                );
            }
        }
        assert!(Pattern::new("^.*$").unwrap().matches_text(&[], "a\nb"));
    }

    /// Tried from every place for each wildcard, as the other engine does, this would not end.
    #[test]
    fn many_wildcards_over_a_long_text_are_read_once() {
        let pattern = Pattern::new("^[^/]*a[^/]*a[^/]*a[^/]*b$").unwrap();
        assert!(!pattern.matches_text(&[], &"a".repeat(200_000)));
    }

    #[test]
    fn is_compiled_at_load_or_filled() {
        let fixed = Pattern::new("^\\$1$").unwrap();
        assert!(fixed.compiled.is_some() && fixed.matches(&[], "$1"));
        let filled = Pattern::new("^${1|upper}$").unwrap();
        assert!(filled.matches(&held(&["ab"]), "AB"));
        assert!(!filled.matches(&held(&["ab"]), "ab"));
        assert!(Pattern::new("($1").is_err());
        assert!(Pattern::new("(").is_err());
    }
}
