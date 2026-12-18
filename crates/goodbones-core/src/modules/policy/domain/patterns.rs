//! Patterns, as `packages/core/src/core/patterns.ts` compiles and applies them.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::js_regex::JsRegex;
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
    patterns.map(PatternList::sources).unwrap_or_default()
}

/// `$1`–`$9`, as the target patterns write a capture of the importer.
fn replace_backreferences(pattern: &str, with: &dyn Fn(usize) -> Option<String>) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while let Some(&one) = chars.get(at) {
        if one == '$'
            && let Some(digit) = chars
                .get(at + 1)
                .and_then(|next| next.to_digit(10))
                .filter(|digit| *digit > 0)
        {
            match with(digit as usize) {
                Some(text) => out.push_str(&text),
                None => {
                    out.push('$');
                    out.push(chars.get(at + 1).copied().unwrap_or_default());
                }
            }
            at += 2;
            continue;
        }
        out.push(one);
        at += 1;
    }
    out
}

/// Target patterns are compiled per edge, so they are validated at load with every `$n` read
/// as `x`.
pub fn validate_target_patterns(
    rule_name: &str,
    fields: &[(&str, Option<&PatternList>)],
) -> Result<(), PatternInvalid> {
    for (field, patterns) in fields {
        for source in sources_of(*patterns) {
            let placeholder = replace_backreferences(&source, &|_| Some("x".to_owned()));
            compile_pattern(rule_name, field, &placeholder)?;
        }
    }
    Ok(())
}

/// A capture is data, not pattern syntax: every metacharacter in it is escaped.
fn escape_capture(capture: &str) -> String {
    let mut out = String::new();
    for one in capture.chars() {
        if ".*+?^${}()|[]\\".contains(one) {
            out.push('\\');
        }
        out.push(one);
    }
    out
}

pub fn substitute(pattern: &str, captures: &[Option<String>]) -> String {
    replace_backreferences(pattern, &|index| {
        captures
            .get(index)
            .cloned()
            .flatten()
            .map(|one| escape_capture(&one))
    })
}

thread_local! {
    /// Substituted target patterns, compiled once per source as the TypeScript engine's
    /// `targetCache` keeps them. A pattern that does not compile is remembered as `None`.
    static TARGETS: RefCell<HashMap<String, Option<JsRegex>>> = RefCell::new(HashMap::new());
}

/// Whether the target pattern, compiled, matches `value`. The cache is skipped, never
/// panicked on, if it is somehow already borrowed.
fn target_matches(source: String, value: &str) -> bool {
    TARGETS.with(|cache| match cache.try_borrow_mut() {
        Ok(mut cache) => cache
            .entry(source)
            .or_insert_with_key(|key| JsRegex::new(key).ok())
            .as_ref()
            .is_some_and(|compiled| compiled.test(value)),
        Err(_) => JsRegex::new(&source).is_ok_and(|compiled| compiled.test(value)),
    })
}

pub fn matches_any(patterns: &[String], captures: &[Option<String>], value: &str) -> bool {
    patterns
        .iter()
        .any(|pattern| target_matches(substitute(pattern, captures), value))
}

pub fn any_matches(patterns: &[JsRegex], value: &str) -> bool {
    patterns.iter().any(|pattern| pattern.test(value))
}

/// What selects a file: the first `from` that matches, unless a `fromNot` does.
pub fn first_from_match(
    from: &[JsRegex],
    from_not: &[JsRegex],
    importer: &str,
) -> Option<Vec<Option<String>>> {
    if any_matches(from_not, importer) {
        return None;
    }
    from.iter().find_map(|pattern| pattern.exec(importer))
}

pub fn target_allowed(
    to: &[String],
    to_not: &[String],
    captures: &[Option<String>],
    target: &str,
) -> bool {
    if !to.is_empty() && !matches_any(to, captures, target) {
        return false;
    }
    !(!to_not.is_empty() && matches_any(to_not, captures, target))
}
