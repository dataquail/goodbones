//! Patterns, as `packages/core/src/core/patterns.ts` compiles and applies them.

use crate::kernel::errors::PatternInvalid;
use crate::kernel::js_regex::JsRegex;
pub use crate::modules::manifest::domain::pattern::{Captures, Pattern, matches_source};
use crate::modules::manifest::domain::rules::PatternList;

/// `new RegExp(pattern)`, or the rule's `PatternInvalid`.
pub fn compile_pattern(
    rule_name: &str,
    field: &str,
    pattern: &str,
) -> Result<JsRegex, PatternInvalid> {
    JsRegex::new(pattern).map_err(|error| PatternInvalid {
        rule_name: rule_name.to_owned(),
        field: field.to_owned(),
        pattern: pattern.to_owned(),
        detail: format!("SyntaxError: {error}"),
    })
}

pub fn compile_patterns(
    rule_name: &str,
    field: &str,
    patterns: Option<&PatternList>,
) -> Result<Vec<JsRegex>, PatternInvalid> {
    sources_of(patterns)
        .iter()
        .map(|one| compile_pattern(rule_name, field, one))
        .collect()
}

pub fn sources_of(patterns: Option<&PatternList>) -> Vec<String> {
    patterns.map_or_default(PatternList::sources)
}

/// Patterns that may name what a rule's `from` captured.
pub fn compile_filled(
    rule_name: &str,
    field: &str,
    patterns: Option<&PatternList>,
) -> Result<Vec<Pattern>, PatternInvalid> {
    let compiled = |source: &String| {
        Pattern::new(source).map_err(|error| PatternInvalid {
            rule_name: rule_name.to_owned(),
            field: field.to_owned(),
            pattern: error.pattern.clone(),
            detail: format!("SyntaxError: {error}"),
        })
    };
    sources_of(patterns).iter().map(compiled).collect()
}

pub fn matches_any(patterns: &[Pattern], captures: &[Option<String>], value: &str) -> bool {
    patterns.iter().any(|one| one.matches(captures, value))
}

pub fn any_matches(patterns: &[JsRegex], value: &str) -> bool {
    patterns.iter().any(|pattern| pattern.test(value))
}

/// What selects a file: the first `from` that matches, unless a `fromNot` does, by its captures.
pub fn first_from_match(
    from: &[JsRegex],
    from_not: &[Pattern],
    importer: &str,
) -> Option<Captures> {
    let captures = from.iter().find_map(|pattern| pattern.exec(importer))?;
    (!matches_any(from_not, &captures, importer)).then_some(captures)
}

/// Whether a file is one that a rule is about but for its `fromNot`.
pub fn is_excepted(from: &[JsRegex], from_not: &[Pattern], importer: &str) -> bool {
    from.iter()
        .find_map(|pattern| pattern.exec(importer))
        .is_some_and(|captures| matches_any(from_not, &captures, importer))
}

pub fn target_allowed(
    to: &[Pattern],
    to_not: &[Pattern],
    captures: &[Option<String>],
    target: &str,
) -> bool {
    if !to.is_empty() && !matches_any(to, captures, target) {
        return false;
    }
    to_not.is_empty() || !matches_any(to_not, captures, target)
}
