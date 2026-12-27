//! The manifest is meant to read like a filesystem, so its patterns are globs rather than the
//! regexes the rule IR speaks. This is the one translation.
//!
//! ```text
//!   *          one path segment, or part of one
//!   **         any number of segments
//!   /**        "…or nothing": `a/**` matches `a` itself as well as `a/b/c`
//!   {name}     a named capture of one segment where it appears in a tree key; elsewhere a
//!              back-reference to the ancestor that declared it
//!   {name|f}   such a back-reference, through a filter
//!   [A-Z]      a character class, passed through as written
//! ```

use indexmap::IndexMap;

use crate::kernel::js_regex::JsRegexError;
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::pattern::group_reference;

/// Capture names to their group numbers, in the order declared.
pub type CaptureIndex = IndexMap<String, usize>;

/// A glob that refers to a capture no ancestor declared: the sentence the TypeScript engine
/// throws.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct GlobError(pub String);

impl From<JsRegexError> for GlobError {
    fn from(error: JsRegexError) -> Self {
        Self(error.to_string())
    }
}

/// What one glob compiled to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobCompilation {
    pub source: String,
    pub captures: CaptureIndex,
    /// Group numbers of the `*`s, when `capturing` asked for them.
    pub wildcards: Vec<usize>,
}

/// What a `{name}` that is declared already compiles to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackReference {
    /// `$n`, for a pattern that is compiled once the capture is known.
    Filled,
    /// `\n`, for a pattern that holds the group itself.
    Matched,
}

/// How to compile one glob.
#[derive(Debug, Clone, Copy)]
pub struct GlobOptions {
    /// `{name}` declares a new capture group, rather than referring to an ancestor's.
    pub declaring: bool,
    pub next_group: usize,
    /// Compile `*` to a capture rather than to `[^/]*`.
    pub capturing: bool,
    pub back_reference: BackReference,
    /// `**/` may be no folder at all, rather than one at the least.
    pub no_folder: bool,
}

impl GlobOptions {
    pub fn declaring(next_group: usize) -> Self {
        Self {
            declaring: true,
            next_group,
            capturing: false,
            back_reference: BackReference::Filled,
            no_folder: false,
        }
    }

    pub fn referring(next_group: usize) -> Self {
        Self {
            declaring: false,
            next_group,
            capturing: false,
            back_reference: BackReference::Filled,
            no_folder: false,
        }
    }

    /// An entry's `files`: it declares captures, and matches again one that the node declared.
    pub fn selecting(next_group: usize) -> Self {
        Self {
            back_reference: BackReference::Matched,
            no_folder: true,
            ..Self::declaring(next_group)
        }
    }

    /// A pattern behind one that holds the groups it refers to.
    pub fn matching(next_group: usize) -> Self {
        Self {
            back_reference: BackReference::Matched,
            ..Self::referring(next_group)
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Token {
    Literal(char),
    Class(String),
    /// The name, and the filter it goes through.
    Capture(String, Option<String>),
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

/// The end of a word at `at`: a letter, then letters and digits.
fn word_at(chars: &[char], at: usize) -> Option<usize> {
    if !chars.get(at).is_some_and(char::is_ascii_alphabetic) {
        return None;
    }
    let mut end = at + 1;
    while chars.get(end).is_some_and(char::is_ascii_alphanumeric) {
        end += 1;
    }
    Some(end)
}

/// The ends of the name, and of the filter, of a capture written at `at`.
fn capture_at(chars: &[char], at: usize) -> Option<(usize, Option<usize>)> {
    if chars.get(at) != Some(&'{') {
        return None;
    }
    let name = word_at(chars, at + 1)?;
    match chars.get(name) {
        Some('}') => Some((name, None)),
        Some('|') => {
            let filter = word_at(chars, name + 1)?;
            (chars.get(filter) == Some(&'}')).then_some((name, Some(filter)))
        }
        _ => None,
    }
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
        } else if let Some((name, filter)) = capture_at(&chars, at) {
            out.push(Token::Capture(
                text(at + 1, name),
                filter.map(|end| text(name + 1, end)),
            ));
            at = filter.unwrap_or(name) + 1;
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

/// The names of the `{capture}`s written in a glob, in order.
pub fn captures_in(glob: &str) -> Vec<String> {
    tokens(glob)
        .into_iter()
        .filter_map(|token| match token {
            Token::Capture(name, _) => Some(name),
            Token::Literal(_)
            | Token::Class(_)
            | Token::DoubleStar
            | Token::Star
            | Token::Question => None,
        })
        .collect()
}

/// Whether a glob puts a capture through a filter.
pub fn names_a_filter(glob: &str) -> bool {
    tokens(glob)
        .iter()
        .any(|token| matches!(token, Token::Capture(_, Some(_))))
}

/// The sentence for a filter where a pattern reads a name, and does not write one.
pub fn no_filter_here(glob: &str) -> String {
    format!(
        "\"{glob}\" puts a capture through a filter, and it reads the name: a pattern cannot undo a filter. Capture the name as it is, and filter it where a rule refers to it."
    )
}

/// A path as a glob that matches it and nothing else: each character a glob gives a meaning stands
/// in a class of its own, as `[` does in the folder `[slug]`. A `|` parts a key before its classes are
/// read, so it becomes a `?`.
pub fn literal_glob(path: &str) -> String {
    let mut out = String::new();
    for one in path.chars() {
        match one {
            '[' | '{' | '}' | '*' | '?' => {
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

/// What is wrong with a brace that is no `{capture}`: as text it would match nothing that anyone
/// meant, and a rule could prove itself with it. `inside` is what each pair of braces holds.
pub fn brace_refused(glob: &str, filters: Filters<'_>) -> String {
    let odd = glob
        .split('{')
        .skip(1)
        .filter_map(|one| one.split_once('}').map(|(inside, _)| inside))
        .find(|inside| capture_named(inside).is_none());
    let hint = odd.and_then(|inside| {
        if inside.contains(',') {
            return Some("For one of several names, write a list of patterns.".to_owned());
        }
        let (name, filter) = match inside.split_once('|') {
            Some((name, filter)) => (name.trim(), Some(filter.trim())),
            None => (inside.trim(), None),
        };
        let meant = match filter {
            Some(filter) if filter.contains('|') => {
                return Some("A capture goes through one filter.".to_owned());
            }
            Some(filter) => format!("{name}|{}", filters.nearest(filter)?),
            None => name.to_owned(),
        };
        capture_named(&meant)?;
        Some(format!("Did you mean `{{{meant}}}`?"))
    });
    format!(
        "has a brace that is no {{capture}}. {}",
        hint.unwrap_or_else(|| {
            "A name is letters and digits, and begins with a letter; so is a filter, after a `|`."
                .to_owned()
        })
    )
}

/// The capture that a pair of braces holding `inside` is.
pub fn capture_named(inside: &str) -> Option<String> {
    let mut all = tokens(&format!("{{{inside}}}")).into_iter();
    match (all.next(), all.next()) {
        (Some(Token::Capture(name, _)), None) => Some(name),
        _ => None,
    }
}

/// Refuses a glob with a brace that is no `{capture}`.
pub fn no_stray_brace(glob: &str, filters: Filters<'_>) -> Result<(), GlobError> {
    let is_stray = tokens(glob)
        .iter()
        .any(|one| matches!(one, Token::Literal('{' | '}')));
    if !is_stray {
        return Ok(());
    }
    Err(GlobError(format!(
        "pattern \"{glob}\" {} For a brace as it is, write `[{{]` and `[}}]`.",
        brace_refused(glob, filters)
    )))
}

/// What an `except` leaves out: the path it names, or the folder and what is beneath it, and never
/// what only begins as it does.
pub fn excepting(
    glob: &str,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<String, GlobError> {
    if matches!(glob, "" | "/") {
        return Err(GlobError(
            "an `except` names no path. Leave it out, or name what the rule is not about."
                .to_owned(),
        ));
    }
    Ok(whole(&referring_source(glob, captures, filters)?))
}

/// A template with each `{name}` that `value` answers filled in, and any other as it is written.
pub fn fill(template: &str, value: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some((before, from)) = rest.split_once('{') {
        out.push_str(before);
        let filled = from
            .split_once('}')
            .and_then(|(name, after)| Some((value(name)?, after)));
        if let Some((text, after)) = filled {
            out.push_str(&text);
            rest = after;
        } else {
            out.push('{');
            rest = from;
        }
    }
    out.push_str(rest);
    out
}

/// A glob that refers to captures, through the filters it may name.
pub fn referring_source(
    glob: &str,
    captures: &CaptureIndex,
    filters: Filters<'_>,
) -> Result<String, GlobError> {
    let options = GlobOptions::referring(1);
    Ok(compile_glob(glob, captures, options, Some(filters))?.source)
}

/// Compiles one glob that takes no filter to a JavaScript regex source. A `{name}` the glob refers
/// to that no ancestor declared is a sentence the TypeScript engine throws.
pub fn glob_to_regex_source(
    glob: &str,
    captures: &CaptureIndex,
    options: GlobOptions,
) -> Result<GlobCompilation, GlobError> {
    compile_glob(glob, captures, options, None)
}

fn compile_glob(
    glob: &str,
    captures: &CaptureIndex,
    options: GlobOptions,
    filters: Option<Filters<'_>>,
) -> Result<GlobCompilation, GlobError> {
    no_stray_brace(glob, filters.unwrap_or_default())?;
    let mut declared = captures.clone();
    let mut wildcards = Vec::new();
    let mut group = options.next_group;
    let mut out = String::new();
    let mut tokens = tokens(glob).into_iter().peekable();
    let mut starts_a_segment = true;
    while let Some(token) = tokens.next() {
        let is_first = std::mem::replace(&mut starts_a_segment, token == Token::Literal('/'));
        match token {
            Token::DoubleStar
                if options.no_folder
                    && is_first
                    && tokens.next_if_eq(&Token::Literal('/')).is_some() =>
            {
                out.push_str("(?:.*/)?");
                starts_a_segment = true;
            }
            Token::DoubleStar => out.push_str(".*"),
            Token::Star if options.capturing => {
                wildcards.push(group);
                out.push_str("([^/]*)");
                group += 1;
            }
            Token::Star => out.push_str("[^/]*"),
            Token::Question => out.push_str("[^/]"),
            Token::Class(class) => out.push_str(&class),
            Token::Capture(_, Some(_)) if options.declaring => {
                return Err(GlobError(no_filter_here(glob)));
            }
            Token::Capture(name, filter) => {
                if options.declaring && !declared.contains_key(&name) {
                    declared.insert(name, group);
                    out.push_str("([^/]+)");
                    group += 1;
                } else {
                    let Some(index) = declared.get(&name) else {
                        let hint = if filter.is_some() {
                            ". For one of several names, write a list of patterns"
                        } else {
                            ""
                        };
                        return Err(GlobError(format!(
                            "pattern \"{glob}\" references {{{name}}}, which no ancestor path declares{hint}"
                        )));
                    };
                    let filter = match (&filter, filters) {
                        (None, _) => None,
                        (Some(filter), Some(filters)) => Some(
                            filters
                                .lowered(filter)
                                .map_err(|why| GlobError(format!("pattern \"{glob}\": {why}.")))?,
                        ),
                        (Some(filter), None) => {
                            return Err(GlobError(format!(
                                "pattern \"{glob}\" puts {{{name}}} through `{filter}`, and no filter can stand there."
                            )));
                        }
                    };
                    match options.back_reference {
                        BackReference::Filled => {
                            out.push_str(&group_reference(*index, filter.as_deref()));
                        }
                        // In a group, so that a digit after it is not read as part of the number.
                        BackReference::Matched => {
                            out.push_str("(?:\\");
                            out.push_str(&index.to_string());
                            out.push(')');
                        }
                    }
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

/// Expands the first alias the glob is, or starts with.
pub fn expand_aliases(glob: &str, aliases: &IndexMap<String, String>) -> String {
    for (alias, target) in aliases {
        if glob == alias {
            return target.clone();
        }
        if let Some(rest) = glob.strip_prefix(alias.as_str())
            && rest.starts_with('/')
        {
            return format!("{target}{rest}");
        }
    }
    glob.to_owned()
}

pub fn anchored(source: &str) -> String {
    format!("^{source}$")
}

/// A pattern of how a path begins, held to whole paths: the one it names, or the folder and what is
/// beneath it. With a `/` at its end it is a folder, and takes only what is beneath. One that is about
/// every path stays as it is.
pub fn ended(prefix: &str) -> String {
    if matches!(prefix, "^" | "^.*") {
        prefix.to_owned()
    } else if prefix.ends_with('/') {
        format!("{prefix}.*$")
    } else if prefix.ends_with("/.*)?") {
        format!("{prefix}$")
    } else {
        format!("{prefix}(?:/.*)?$")
    }
}

/// A pattern of how a path begins, that stops where the name of a folder or a file does.
pub fn parted(prefix: &str) -> String {
    if prefix.ends_with('/') || prefix == "^" {
        prefix.to_owned()
    } else {
        format!("{prefix}(?=/|$)")
    }
}

/// What a lowered glob over paths selects, as [`ended`] says.
pub fn whole(source: &str) -> String {
    ended(&prefixed(source))
}

pub fn prefixed(source: &str) -> String {
    format!("^{source}")
}

#[cfg(test)]
mod tests {
    use super::{
        CaptureIndex, GlobOptions, excepting, fill, glob_to_regex_source, literal_glob,
        referring_source,
    };
    use crate::kernel::js_regex::JsRegex;
    use crate::modules::manifest::domain::filters::Filters;

    fn source(glob: &str) -> String {
        glob_to_regex_source(glob, &CaptureIndex::new(), GlobOptions::declaring(1))
            .unwrap()
            .source
    }

    #[test]
    fn fills_what_it_knows_and_leaves_the_rest() {
        let value = |name: &str| (name == "a").then(|| "{b}".to_owned());
        assert_eq!(fill("x/{a}_{b}/{a", &value), "x/{b}_{b}/{a");
        assert_eq!(fill("{{a}}", &value), "{{b}}");
    }

    #[test]
    fn a_selector_matches_a_declared_capture_again_and_no_folder() {
        let declared: CaptureIndex = std::iter::once(("m".to_owned(), 1)).collect();
        let source = |glob: &str, options| {
            glob_to_regex_source(glob, &declared, options)
                .unwrap()
                .source
        };
        let selecting = GlobOptions::selecting(2);
        assert_eq!(
            source("**/{x}_{m}2.rs", selecting),
            "(?:.*/)?([^/]+)_(?:\\1)2\\.rs"
        );
        assert_eq!(source("a/**/**/b", selecting), "a/(?:.*/)?(?:.*/)?b");
        assert_eq!(source("a**/b/**", selecting), "a.*/b(?:/.*)?");
        assert_eq!(source("**/{m}", GlobOptions::matching(2)), ".*/(?:\\1)");
    }

    #[test]
    fn a_path_as_a_glob_matches_itself_alone() {
        for path in [
            "src/[slug]",
            "src/{id}",
            "src/a*b?",
            "src/(x)+[...all]",
            "src/a|b",
            "src/}{",
        ] {
            let pattern = JsRegex::new(&format!("^{}$", source(&literal_glob(path)))).unwrap();
            assert!(pattern.test(path), "{path}");
        }
        let slug = JsRegex::new(&format!("^{}$", source(&literal_glob("src/[slug]")))).unwrap();
        assert!(!slug.test("src/s"));
    }

    #[test]
    fn a_path_is_a_file_or_a_folder_and_one_with_a_slash_a_folder() {
        for (glob, taken, not) in [
            (
                "src/gen",
                vec!["src/gen", "src/gen/a.ts"],
                vec!["src/gen.ts", "src/generated.ts"],
            ),
            (
                "src/gen/",
                vec!["src/gen/a.ts"],
                vec!["src/gen", "src/generated.ts"],
            ),
            ("src/gen/**", vec!["src/gen/a.ts"], vec!["src/generated.ts"]),
            ("src/*", vec!["src/a.ts", "src/a/b.ts"], vec!["src"]),
            (
                "src/*/",
                vec!["src/a/b.ts", "src/a/b/c.ts"],
                vec!["src/a.ts"],
            ),
            (
                "src/**/",
                vec!["src/a/b.ts", "src/a/b/c.ts"],
                vec!["src/a.ts"],
            ),
            (
                "src/g*/",
                vec!["src/g/a.ts", "src/gen/a.ts"],
                vec!["src/generated.ts"],
            ),
            ("src/*/*/", vec!["src/a/b/c.ts"], vec!["src/a/b.ts"]),
        ] {
            let source = excepting(glob, &CaptureIndex::new(), Filters::default()).unwrap();
            let pattern = JsRegex::new(&source).unwrap();
            for one in taken {
                assert!(pattern.test(one), "{glob} takes {one}");
            }
            for one in not {
                assert!(!pattern.test(one), "{glob} does not take {one}");
            }
        }
    }

    #[test]
    fn a_brace_that_is_no_capture_is_refused_with_what_was_meant() {
        let declared: CaptureIndex = std::iter::once(("m".to_owned(), 1)).collect();
        for (glob, hint) in [
            ("{m|snake_case}Root", "Did you mean `{m|snake}`?"),
            ("{m|kebab-case}", "Did you mean `{m|kebab}`?"),
            ("{m | pascal}", "Did you mean `{m|pascal}`?"),
            ("{m|pascal|lower}", "A capture goes through one filter."),
            ("{m|}", "A name is letters and digits"),
            ("{m_x}", "A name is letters and digits"),
            ("{a,b}", "write a list of patterns"),
            ("{m}{", "A name is letters and digits"),
            ("m}", "A name is letters and digits"),
            ("{m|snakeCase}", "Did you mean `snake`?"),
        ] {
            let error = referring_source(glob, &declared, Filters::default()).unwrap_err();
            assert!(error.0.contains(hint), "{glob}: {error}");
        }
        assert_eq!(
            referring_source("[{]{m}[}]", &declared, Filters::default()).unwrap(),
            "[{]$1[}]"
        );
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
