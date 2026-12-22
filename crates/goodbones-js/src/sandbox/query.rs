//! What a module asks of a file's tree. A query runs on the module's own thread, under the same
//! deadline: nothing can interrupt one, so a caller that must stop waiting leaves the thread
//! behind, as it does for a built-in that never looks at the interrupt.
//!
//! An overflow of the stack ends the process on any thread, so a rule is measured before the
//! matcher sees it. The matcher recurses once for each level of a rule and for each level of a
//! pattern's syntax, and no level of syntax is shorter than a byte: a bound on the text of a
//! pattern is a bound on its depth. For some rules it recurses over the file too, so it is handed
//! the depth it may go to, and the bytes it may copy: neither is QuickJS's to count.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::kernel::value::json_quote;
use goodbones_core::ports::syntax_matcher::{QueryFailed, QueryLimits, SyntaxTree};
use serde_json::{Value as Json, json};

use crate::bounds::{
    MATCH_BYTES, RULE_BYTES, RULE_DEPTH, RULE_REGEXES, RULE_TEXT_BYTES, SUBJECT_DEPTH,
};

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
        Json::Null | Json::Bool(_) | Json::Number(_) | Json::String(_) => Ok(()),
    }
}

/// Why a query has no answer.
pub(super) enum Unanswered {
    /// The matcher's own refusal of the rule, which a module may catch, as in Node.
    Invalid(String),
    /// A bound, which fails the run.
    Bound(String),
    /// Out of time.
    Late,
}

/// The matches of a rule in `file`, as a JSON document.
pub(super) fn find_all(
    syntax: &dyn SyntaxTree,
    file: &str,
    rule: &str,
    late: &dyn Fn() -> bool,
) -> Result<String, Unanswered> {
    if rule.len() > RULE_BYTES {
        return Err(Unanswered::Bound(too_long()));
    }
    let rule: Json = serde_json::from_str(rule)
        .map_err(|error| Unanswered::Bound(format!("the syntax rule does not read: {error}")))?;
    measure(&rule, 0, &mut 0).map_err(Unanswered::Bound)?;
    let too_large = || {
        Unanswered::Bound(format!(
            "what the rule finds in {} is larger than the {} MiB it may be",
            json_quote(file),
            MATCH_BYTES / (1024 * 1024)
        ))
    };
    let limits = QueryLimits {
        depth: SUBJECT_DEPTH,
        bytes: MATCH_BYTES,
        late,
    };
    let found = syntax
        .find_within(&rule, &limits)
        .map_err(|failed| match failed {
            QueryFailed::Invalid(invalid) => Unanswered::Invalid(invalid.to_string()),
            QueryFailed::TooDeep { depth, limit } => Unanswered::Bound(format!(
                "{} nests {depth} levels deep, past the {limit} a rule may look through that writes a metavariable twice or has a `has` whose `stopBy` is a rule",
                json_quote(file)
            )),
            QueryFailed::TooLarge { .. } => too_large(),
            QueryFailed::Late => Unanswered::Late,
        })?;
    let mut out = String::from("[");
    for one in found {
        if out.len() > 1 {
            out.push(',');
        }
        let one = json!({
            "text": one.text,
            "captures": one.captures.into_iter().collect::<Vec<_>>(),
            "range": one.range,
            "anchor": one.anchor,
        });
        out.push_str(&one.to_string());
        // Escaped, a text may be six times as long as it was counted.
        if out.len() > MATCH_BYTES {
            return Err(too_large());
        }
    }
    out.push(']');
    Ok(out)
}
