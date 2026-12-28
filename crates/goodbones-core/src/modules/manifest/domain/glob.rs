//! The manifest is meant to read like a filesystem, so its patterns are globs rather than the
//! regexes the rule IR speaks. This is the one translation.
//!
//! ```text
//!   *          one path segment, or part of one
//!   **         any number of segments
//!   /**        "…or nothing": `a/**` matches `a` itself as well as `a/b/c`
//!   {name}     a named capture of one segment where it appears in a tree key; elsewhere a
//!              back-reference to the ancestor that declared it
//!   [A-Z]      a character class, passed through as written
//! ```

use indexmap::IndexMap;

/// Capture names to their group numbers, in the order declared.
pub type CaptureIndex = IndexMap<String, usize>;

/// A glob that refers to a capture no ancestor declared: the sentence the TypeScript engine
/// throws.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct GlobError(pub String);

/// What one glob compiled to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobCompilation {
    pub source: String,
    pub captures: CaptureIndex,
    /// Group numbers of the `*`s, when `capturing` asked for them.
    pub wildcards: Vec<usize>,
}

/// How to compile one glob.
#[derive(Debug, Clone, Copy)]
pub struct GlobOptions {
    /// `{name}` declares a new capture group, rather than referring to an ancestor's.
    pub declaring: bool,
    pub next_group: usize,
    /// Compile `*` to a capture rather than to `[^/]*`.
    pub capturing: bool,
}

impl GlobOptions {
    pub fn declaring(next_group: usize) -> Self {
        Self {
            declaring: true,
            next_group,
            capturing: false,
        }
    }

    pub fn referring(next_group: usize) -> Self {
        Self {
            declaring: false,
            next_group,
            capturing: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Literal(char),
    Class(String),
    Capture(String),
    DoubleStar,
    Star,
    Question,
}

fn class_at(chars: &[char], at: usize) -> Option<usize> {
    // `\[\^?[^\]]+\]`: try with the caret taken, then without.
    let close = |from: usize| -> Option<usize> {
        let mut end = from;
        while chars.get(end).is_some_and(|one| *one != ']') {
            end += 1;
        }
        (end > from && chars.get(end) == Some(&']')).then_some(end + 1)
    };
    if chars.get(at) != Some(&'[') {
        return None;
    }
    if chars.get(at + 1) == Some(&'^')
        && let Some(end) = close(at + 2)
    {
        return Some(end);
    }
    close(at + 1)
}

fn capture_at(chars: &[char], at: usize) -> Option<usize> {
    if chars.get(at) != Some(&'{') || !chars.get(at + 1).is_some_and(char::is_ascii_alphabetic) {
        return None;
    }
    let mut end = at + 2;
    while chars.get(end).is_some_and(char::is_ascii_alphanumeric) {
        end += 1;
    }
    (chars.get(end) == Some(&'}')).then_some(end + 1)
}

pub(crate) fn tokens(glob: &str) -> Vec<Token> {
    let chars: Vec<char> = glob.chars().collect();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        let text = |from: usize, to: usize| -> String {
            chars
                .get(from..to)
                .map_or_default(|slice| slice.iter().collect())
        };
        if let Some(end) = class_at(&chars, at) {
            out.push(Token::Class(text(at, end)));
            at = end;
        } else if let Some(end) = capture_at(&chars, at) {
            out.push(Token::Capture(text(at + 1, end - 1)));
            at = end;
        } else if one == '*' && chars.get(at + 1) == Some(&'*') {
            out.push(Token::DoubleStar);
            at += 2;
        } else if one == '*' {
            out.push(Token::Star);
            at += 1;
        } else if one == '?' {
            out.push(Token::Question);
            at += 1;
        } else {
            out.push(Token::Literal(one));
            at += 1;
        }
    }
    out
}

/// A path as a glob that matches it and nothing else: each character a glob gives a meaning stands
/// in a class of its own, as `[` does in the folder `[slug]`. A `|` parts a key before its classes are
/// read, so it becomes a `?`.
pub fn literal_glob(path: &str) -> String {
    let mut out = String::new();
    for one in path.chars() {
        match one {
            '[' | '{' | '*' | '?' => {
                out.push('[');
                out.push(one);
                out.push(']');
            }
            '|' => out.push('?'),
            other => out.push(other),
        }
    }
    out
}

fn escape_literal(one: char, out: &mut String) {
    if ".+^$()|[]\\".contains(one) {
        out.push('\\');
    }
    out.push(one);
}

/// Compiles one glob to a JavaScript regex source. A `{name}` the glob refers to that no
/// ancestor declared is a sentence the TypeScript engine throws.
pub fn glob_to_regex_source(
    glob: &str,
    captures: &CaptureIndex,
    options: GlobOptions,
) -> Result<GlobCompilation, GlobError> {
    let mut declared = captures.clone();
    let mut wildcards = Vec::new();
    let mut group = options.next_group;
    let mut out = String::new();
    for token in tokens(glob) {
        match token {
            Token::DoubleStar => out.push_str(".*"),
            Token::Star if options.capturing => {
                wildcards.push(group);
                out.push_str("([^/]*)");
                group += 1;
            }
            Token::Star => out.push_str("[^/]*"),
            Token::Question => out.push_str("[^/]"),
            Token::Class(class) => out.push_str(&class),
            Token::Capture(name) => {
                if options.declaring && !declared.contains_key(&name) {
                    declared.insert(name, group);
                    out.push_str("([^/]+)");
                    group += 1;
                } else {
                    let Some(index) = declared.get(&name) else {
                        return Err(GlobError(format!(
                            "pattern \"{glob}\" references {{{name}}}, which no ancestor path declares"
                        )));
                    };
                    out.push('$');
                    out.push_str(&index.to_string());
                }
            }
            Token::Literal(one) => escape_literal(one, &mut out),
        }
    }
    // `a/**` should match `a` itself, not just its descendants. In a tree key the group captures
    // nothing: it would take the number of the next capture beneath it.
    if let Some(stem) = out.strip_suffix("/.*") {
        out = if options.declaring {
            format!("{stem}(?:/.*)?")
        } else {
            format!("{stem}(/.*)?")
        };
    }
    Ok(GlobCompilation {
        source: out,
        captures: declared,
        wildcards,
    })
}

pub fn anchored(source: &str) -> String {
    format!("^{source}$")
}

pub fn prefixed(source: &str) -> String {
    format!("^{source}")
}

#[cfg(test)]
mod tests {
    use super::{CaptureIndex, GlobOptions, glob_to_regex_source, literal_glob};
    use crate::kernel::js_regex::JsRegex;

    fn source(glob: &str) -> String {
        glob_to_regex_source(glob, &CaptureIndex::new(), GlobOptions::declaring(1))
            .unwrap()
            .source
    }

    #[test]
    fn a_path_as_a_glob_matches_itself_alone() {
        for path in [
            "src/[slug]",
            "src/{id}",
            "src/a*b?",
            "src/(x)+[...all]",
            "src/a|b",
        ] {
            let pattern = JsRegex::new(&format!("^{}$", source(&literal_glob(path)))).unwrap();
            assert!(pattern.test(path), "{path}");
        }
        let slug = JsRegex::new(&format!("^{}$", source(&literal_glob("src/[slug]")))).unwrap();
        assert!(!slug.test("src/s"));
    }

    #[test]
    fn translates_as_the_typescript_engine_does() {
        assert_eq!(source("src/**"), "src(?:/.*)?");
        assert_eq!(source("*.ts"), "[^/]*\\.ts");
        assert_eq!(source("{module}/[A-Z]*.x?"), "([^/]+)/[A-Z][^/]*\\.x[^/]");
        assert_eq!(source("a[b"), "a\\[b");
        assert_eq!(source("[^]x"), "[^]x");
        assert_eq!(source("(a|b)+$"), "\\(a\\|b\\)\\+\\$");
        let declared =
            glob_to_regex_source("{a}/{b}", &CaptureIndex::new(), GlobOptions::declaring(3))
                .unwrap();
        assert_eq!(declared.source, "([^/]+)/([^/]+)");
        assert_eq!(declared.captures.get("b"), Some(&4));
        let referring =
            glob_to_regex_source("x/{a}", &declared.captures, GlobOptions::referring(5)).unwrap();
        assert_eq!(referring.source, "x/$3");
        assert!(
            glob_to_regex_source("{c}", &CaptureIndex::new(), GlobOptions::referring(1)).is_err()
        );
    }
}
