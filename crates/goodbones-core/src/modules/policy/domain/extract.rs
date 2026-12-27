//! The names that an `extract` finds in a text, and how a finding writes one.

use std::borrow::Cow;
use std::collections::HashSet;
use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use crate::kernel::errors::PatternInvalid;
use crate::kernel::text_regex::{Found, TextRegex};
use crate::modules::manifest::domain::manifest::{ContentSpec, ExtractSpec, FindSpec};
use crate::modules::manifest::domain::requires::{content_regex, fill_filtered};

/// The most characters of a name that a finding writes, as it writes them.
const SHOWN: usize = 120;

#[derive(Debug, Clone)]
struct Finding {
    regex: TextRegex,
    unless: Vec<String>,
    as_: String,
}

impl Finding {
    /// The name that a match gives, as it is; `None` where it gives none.
    fn name(&self, found: &Found<'_>) -> Option<String> {
        let mut unless = self.unless.iter();
        if !self.unless.is_empty() && unless.all(|one| found.group(one).is_some()) {
            return None;
        }
        let name = fill_filtered(&self.as_, &|group| {
            Some(found.group(group).unwrap_or_default().to_owned())
        });
        (!name.is_empty()).then_some(name)
    }
}

/// A compiled `extract`.
#[derive(Debug, Clone)]
pub struct CompiledExtract {
    when: Option<TextRegex>,
    drop: Vec<TextRegex>,
    find: Finding,
    known: Option<Finding>,
}

pub fn compile_extract(
    rule_name: &str,
    extract: &ExtractSpec,
) -> Result<CompiledExtract, PatternInvalid> {
    let regex = |field: &str, content: &ContentSpec| {
        content_regex(content).map_err(|error| PatternInvalid {
            rule_name: rule_name.to_owned(),
            field: format!("extract.{field}"),
            pattern: content.regex.clone(),
            detail: error.to_string(),
        })
    };
    let finding = |field: &str, spec: &FindSpec| {
        Ok(Finding {
            regex: regex(field, &spec.regex)?,
            unless: spec.unless.clone().unwrap_or_default(),
            as_: spec.as_.clone(),
        })
    };
    Ok(CompiledExtract {
        when: extract
            .when
            .as_ref()
            .map(|one| regex("when", one))
            .transpose()?,
        drop: extract
            .drop
            .iter()
            .flatten()
            .map(|one| regex("drop", one))
            .collect::<Result<_, _>>()?,
        find: finding("find", &extract.find)?,
        known: extract
            .known
            .as_ref()
            .map(|one| finding("known", one))
            .transpose()?,
    })
}

impl CompiledExtract {
    /// The names in a text, each once, in the order they are first written.
    pub fn names_in(&self, text: &str) -> Vec<String> {
        if self.when.as_ref().is_some_and(|when| !when.is_match(text)) {
            return Vec::new();
        }
        let mut text = Cow::Borrowed(text);
        for drop in &self.drop {
            if let Cow::Owned(cut) = drop.cut_from(&text) {
                text = Cow::Owned(cut);
            }
        }
        let known = self.known.iter();
        let mut passed: HashSet<String> = known
            .flat_map(|known| known.regex.each(&text).filter_map(|one| known.name(&one)))
            .collect();
        let found = self.find.regex.each(&text);
        found
            .filter_map(|one| self.find.name(&one))
            .filter(|name| passed.insert(name.clone()))
            .collect()
    }
}

/// U+2028 and U+2029 end a line in an editor, and are no control characters.
fn is_odd(one: char) -> bool {
    one.is_control() || matches!(one, '\u{2028}' | '\u{2029}')
}

/// A `\` is escaped too, or one before an `n` would be read as a line end.
fn on_one_line(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for one in name.chars() {
        if is_odd(one) || one == '\\' {
            out.extend(one.escape_default());
        } else {
            out.push(one);
        }
    }
    out
}

/// A name as a finding has it, on one line. A long one is cut, and ends in a digest of the whole, so
/// that two of one beginning stay two findings.
pub fn shown(name: &str) -> String {
    let line = on_one_line(name);
    let Some((end, _)) = line.char_indices().nth(SHOWN) else {
        return line;
    };
    let mut out = format!("{}…", line.get(..end).unwrap_or_default());
    for byte in Sha256::digest(name.as_bytes()).iter().take(4) {
        // Writing to a `String` cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::*;

    fn names(extract: Value, text: &str) -> Vec<String> {
        let extract = serde_json::from_value(extract).unwrap();
        compile_extract("r", &extract).unwrap().names_in(text)
    }

    fn mentions(more: &Value) -> Value {
        let mut extract =
            json!({ "find": { "regex": "(?<at>@)?(?<who>[a-z]+)(?<of>:)?", "as": "{who}" } });
        for (key, value) in more.as_object().unwrap() {
            if key == "find" {
                extract["find"]["unless"] = value["unless"].clone();
            } else {
                extract[key] = value.clone();
            }
        }
        // Every group of the regex has a use only where `unless` names it, which lowering asks.
        extract
    }

    #[test]
    fn each_step() {
        let text = "note: @ann bob: @cy: ann # dan";
        assert_eq!(
            names(mentions(&json!({})), text),
            ["note", "ann", "bob", "cy", "dan"]
        );
        assert_eq!(
            names(
                mentions(&json!({ "find": { "unless": ["at", "of"] } })),
                text
            ),
            ["note", "ann", "bob", "dan"]
        );
        assert_eq!(
            names(
                mentions(&json!({ "drop": [{ "regex": "#.*$" }, { "regex": "b" }] })),
                text
            ),
            ["note", "ann", "o", "cy"]
        );
        assert_eq!(
            names(
                mentions(&json!({ "known": { "regex": "(?<who>[a-z]+):", "as": "{who}" } })),
                text
            ),
            ["ann", "dan"]
        );
        let when = |regex: &str| mentions(&json!({ "when": { "regex": regex, "flags": "i" } }));
        assert!(names(when("^TODO"), text).is_empty());
        assert_eq!(names(when("^NOTE"), text).len(), 5);
    }

    #[test]
    fn a_name_is_one_line_with_a_bound() {
        let all = json!({ "find": { "regex": "(?<a>.+)", "flags": "s", "as": "{a}" } });
        let raw = "a\nb\u{2028}c\t";
        assert_eq!(names(all, raw), [raw]);
        assert_eq!(shown(raw), "a\\nb\\u{2028}c\\t");
        assert_eq!(shown("a\\nb"), "a\\\\nb");
        assert_eq!(shown(&"é".repeat(SHOWN)), "é".repeat(SHOWN));
        let (one, two) = (shown(&"é".repeat(SHOWN + 1)), shown(&"é".repeat(SHOWN + 2)));
        assert_eq!(one.chars().count(), SHOWN + 9);
        assert_ne!(one, two);
    }

    /// Matches are read one after the other, so many cost what their text does.
    #[test]
    fn a_long_text_full_of_names_is_read_in_time_linear_in_it() {
        let text: String = (0..120_000).map(|at| format!("@n{at}: ")).collect();
        assert!(text.len() > 900_000);
        let extract = json!({
            "when": { "regex": "^@" },
            "drop": [{ "regex": "#.*$", "flags": "m" }],
            "find": { "regex": "@(?<who>[a-z0-9]+)", "as": "{who}" },
            "known": { "regex": "~(?<who>[a-z0-9]+)", "as": "{who}" },
        });
        let start = Instant::now();
        assert_eq!(names(extract, &text).len(), 120_000);
        assert!(start.elapsed() < Duration::from_secs(10));
    }
}
