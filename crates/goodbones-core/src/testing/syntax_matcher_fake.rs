use std::collections::HashMap;
use std::sync::Arc;

use indexmap::IndexMap;

use crate::ports::{
    Position, QueryFailed, QueryLimits, Range, SyntaxMatch, SyntaxMatcher, SyntaxRuleInvalid,
    SyntaxTree,
};

/// One match as a test states it: the text, its captures, the anchor, and optionally a line; the
/// rest of the range is filled in. `rule` narrows it to one rule (compared as its JSON text), so a test
/// about two `syntax` terms can answer each differently.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StagedMatch {
    pub text: String,
    pub captures: IndexMap<String, String>,
    pub anchor: Option<String>,
    pub line: Option<i64>,
    pub rule: Option<serde_json::Value>,
}

/// Keyed by the source text, as the extractor fake is. A text not staged parses to no matches;
/// a file whose extension is not among `extensions` (when they are given) does not parse at all,
/// the shape of a language with no matcher.
#[derive(Debug, Clone, Default)]
pub struct SyntaxMatcherFake {
    staged: HashMap<String, Vec<StagedMatch>>,
    extensions: Option<Vec<String>>,
}

impl SyntaxMatcherFake {
    pub fn new() -> Self {
        Self::default()
    }

    /// Stages what a text's syntax yields.
    #[must_use]
    pub fn with(mut self, text: &str, matches: Vec<StagedMatch>) -> Self {
        self.staged.insert(text.to_owned(), matches);
        self
    }

    /// Only files ending in one of these parse.
    #[must_use]
    pub fn extensions(mut self, extensions: &[&str]) -> Self {
        self.extensions = Some(extensions.iter().map(|one| (*one).to_owned()).collect());
        self
    }
}

impl SyntaxMatcher for SyntaxMatcherFake {
    fn parse(&self, file: &str, text: &str) -> Option<Box<dyn SyntaxTree>> {
        if let Some(extensions) = &self.extensions
            && !extensions
                .iter()
                .any(|extension| file.ends_with(extension.as_str()))
        {
            return None;
        }
        Some(Box::new(FakeTree {
            matches: self.staged.get(text).cloned().unwrap_or_default(),
        }))
    }
}

#[derive(Clone)]
struct FakeTree {
    matches: Vec<StagedMatch>,
}

const ZERO: Position = Position { line: 0, column: 0 };

impl SyntaxTree for FakeTree {
    fn find_all(&self, rule: &serde_json::Value) -> Result<Vec<SyntaxMatch>, SyntaxRuleInvalid> {
        Ok(self
            .matches
            .iter()
            // Compared as written, key order included, as the TypeScript fake compares
            // `JSON.stringify` of each.
            .filter(|one| {
                one.rule.as_ref().is_none_or(|staged| {
                    serde_json::to_string(staged).ok() == serde_json::to_string(rule).ok()
                })
            })
            .map(|one| SyntaxMatch {
                text: one.text.clone(),
                captures: one.captures.clone(),
                range: match one.line {
                    None => Range {
                        start: ZERO,
                        end: ZERO,
                    },
                    Some(line) => Range {
                        start: Position { line, column: 0 },
                        end: Position {
                            line,
                            column: i64::try_from(one.text.encode_utf16().count())
                                .unwrap_or(i64::MAX),
                        },
                    },
                },
                anchor: one.anchor.clone(),
            })
            .collect())
    }

    fn find_within(
        &self,
        rule: &serde_json::Value,
        _limits: &QueryLimits<'_>,
    ) -> Result<Vec<SyntaxMatch>, QueryFailed> {
        Ok(self.find_all(rule)?)
    }

    fn anchor_at(&self, position: Position) -> Option<String> {
        self.matches
            .iter()
            .find(|one| one.line == Some(position.line))
            .and_then(|one| one.anchor.clone())
    }

    fn shared(&self) -> Arc<dyn SyntaxTree + Send + Sync> {
        Arc::new(self.clone())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{StagedMatch, SyntaxMatcherFake};
    use crate::ports::SyntaxMatcher;

    #[test]
    fn narrows_to_a_rule_written_in_the_same_key_order() {
        let matcher = SyntaxMatcherFake::new().with(
            "f()",
            vec![StagedMatch {
                text: "f()".to_owned(),
                rule: Some(json!({ "pattern": "f()", "kind": "call" })),
                ..StagedMatch::default()
            }],
        );
        let tree = matcher.parse("a.ts", "f()").unwrap();
        let same = json!({ "pattern": "f()", "kind": "call" });
        let reordered = json!({ "kind": "call", "pattern": "f()" });
        assert_eq!(tree.find_all(&same).unwrap().len(), 1);
        assert!(tree.find_all(&reordered).unwrap().is_empty());
    }
}
