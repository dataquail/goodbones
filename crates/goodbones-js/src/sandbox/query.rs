//! What a module asks of a file's tree. A query runs on the module's own thread, under the same
//! deadline: nothing can interrupt one, so a caller that must stop waiting leaves the thread
//! behind, as it does for a built-in that never looks at the interrupt.
//!
//! An overflow of the stack ends the process on any thread, so a rule is measured before the
//! matcher sees it. The matcher recurses once for each level of a rule and for each level of a
//! pattern's syntax, and no level of syntax is shorter than a byte: a bound on the text of a
//! pattern is a bound on its depth.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::ports::syntax_matcher::SyntaxTree;
use serde_json::{Value as Json, json};

use crate::bounds::{RULE_BYTES, RULE_DEPTH, RULE_REGEXES, RULE_TEXT_BYTES};

/// `SourceFacts` as the TypeScript engine's object reads, its `Map` as its entries.
pub(super) fn facts_json(facts: &SourceFacts) -> String {
    let mut out = json!({
        "specifiers": facts.specifiers,
        "bindings": facts.bindings.iter().collect::<Vec<_>>(),
        "memberSites": facts.member_sites,
        "exportSites": facts.export_sites,
    });
    if let (false, Some(object)) = (facts.limits.is_empty(), out.as_object_mut()) {
        object.insert("limits".to_owned(), json!(facts.limits));
    }
    out.to_string()
}

pub(super) fn too_long() -> String {
    format!(
        "the syntax rule is longer than the {} KiB it may be",
        RULE_BYTES / 1024
    )
}

fn measure(rule: &Json, depth: usize, regexes: &mut usize) -> Result<(), String> {
    if depth > RULE_DEPTH {
        return Err(format!(
            "the syntax rule nests past the {RULE_DEPTH} levels it may"
        ));
    }
    match rule {
        Json::String(text) if text.len() > RULE_TEXT_BYTES => Err(format!(
            "the syntax rule holds a pattern longer than the {} KiB one may be",
            RULE_TEXT_BYTES / 1024
        )),
        Json::Array(items) => items
            .iter()
            .try_for_each(|one| measure(one, depth + 1, regexes)),
        Json::Object(object) => object.iter().try_for_each(|(key, one)| {
            if key == "regex" {
                *regexes += 1;
                if *regexes > RULE_REGEXES {
                    return Err(format!(
                        "the syntax rule holds more than the {RULE_REGEXES} `regex` it may"
                    ));
                }
            }
            measure(one, depth + 1, regexes)
        }),
        _ => Ok(()),
    }
}

/// The matches as a JSON document, or the sentence to throw.
pub(super) fn find_all(syntax: &dyn SyntaxTree, rule: &str) -> Result<String, String> {
    if rule.len() > RULE_BYTES {
        return Err(too_long());
    }
    let rule: Json = serde_json::from_str(rule)
        .map_err(|error| format!("the syntax rule is not data: {error}"))?;
    measure(&rule, 0, &mut 0)?;
    let found = syntax.find_all(&rule).map_err(|error| error.to_string())?;
    let found: Json = found
        .iter()
        .map(|one| {
            json!({
                "text": one.text,
                "captures": one.captures.iter().collect::<Vec<_>>(),
                "range": one.range,
                "anchor": one.anchor,
            })
        })
        .collect();
    Ok(found.to_string())
}
