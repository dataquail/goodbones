//! The baseline aggregate (`packages/core/src/core/baseline.ts`).
//!
//! Two properties make it a ratchet rather than a suppression list:
//!
//! - Entries are line-independent fingerprints, so an entry survives edits to the file it names.
//! - An entry that no longer fires is an error, not a shrug: fixing a violation must remove its
//!   entry, or the floor never rises.
//!
//! The file is byte-identical to the one the TypeScript engine writes, so either engine reads the
//! other's.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::kernel::ordering::compare_utf16;
use crate::kernel::violation::Violation;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Baseline {
    /// Always 1.
    pub version: u32,
    pub entries: Vec<String>,
}

impl Default for Baseline {
    fn default() -> Self {
        Self {
            version: 1,
            entries: Vec::new(),
        }
    }
}

impl Baseline {
    /// `baselineOf`: the violations' fingerprints, once each, sorted as JavaScript sorts strings.
    pub fn of<'v>(violations: impl IntoIterator<Item = &'v Violation>) -> Self {
        let mut entries: Vec<String> = violations
            .into_iter()
            .map(Violation::fingerprint)
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        entries.sort_by(|left, right| compare_utf16(left, right));
        Self {
            version: 1,
            entries,
        }
    }

    /// `decodeBaseline` over a file's text. Lenient: text that is not JSON, a value that is not
    /// an object, or `entries` that is not a list reads as the empty baseline, and an entry that
    /// is not a string is dropped.
    pub fn decode(text: &str) -> Self {
        let Ok(raw) = serde_json::from_str::<serde_json::Value>(text) else {
            return Self::default();
        };
        let Some(entries) = raw
            .as_object()
            .and_then(|object| object.get("entries"))
            .and_then(serde_json::Value::as_array)
        else {
            return Self::default();
        };
        Self {
            version: 1,
            entries: entries
                .iter()
                .filter_map(|one| one.as_str().map(str::to_owned))
                .collect(),
        }
    }

    /// `parseBaseline`: the baseline a file's text is, or why it is not one. `decode` answers the
    /// empty baseline for both; a host that reads one says which.
    pub fn parse(text: &str) -> Result<Self, BaselineInvalid> {
        let raw = serde_json::from_str::<serde_json::Value>(text)
            .map_err(|_| BaselineInvalid::NotJson)?;
        let entries = raw
            .as_object()
            .and_then(|object| object.get("entries"))
            .and_then(serde_json::Value::as_array)
            .ok_or(BaselineInvalid::NoEntries)?;
        Ok(Self {
            version: 1,
            entries: entries
                .iter()
                .filter_map(|one| one.as_str().map(str::to_owned))
                .collect(),
        })
    }

    /// `serializeBaseline`: `JSON.stringify(baseline, null, 2)` and a newline.
    pub fn serialize(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }

    /// Whether the baseline carries this violation.
    pub fn carries(&self, violation: &Violation) -> bool {
        let fingerprint = violation.fingerprint();
        self.entries.contains(&fingerprint)
    }

    /// `makeBaselineFilter`: the entries as a set, for a host that asks once per violation.
    pub fn filter(&self) -> BaselineFilter<'_> {
        BaselineFilter {
            entries: self.entries.iter().map(String::as_str).collect(),
        }
    }

    /// `staleEntriesOf`: the entries the code no longer produces, in the file's order.
    pub fn stale_entries_of<'v>(
        &self,
        violations: impl IntoIterator<Item = &'v Violation>,
    ) -> Vec<String> {
        let current: HashSet<String> = violations.into_iter().map(Violation::fingerprint).collect();
        self.entries
            .iter()
            .filter(|entry| !current.contains(*entry))
            .cloned()
            .collect()
    }

    /// `unbaselined`: the violations the baseline does not carry.
    pub fn unbaselined<'v>(
        &self,
        violations: impl IntoIterator<Item = &'v Violation>,
    ) -> Vec<&'v Violation> {
        let filter = self.filter();
        violations
            .into_iter()
            .filter(|violation| !filter.is_baselined(violation))
            .collect()
    }
}

/// Why a file's text is not a baseline, in the oracle's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BaselineInvalid {
    #[error("it is not JSON")]
    NotJson,
    #[error("it is not a baseline: it has no `entries` list")]
    NoEntries,
}

/// The baseline's entries as a set.
#[derive(Debug, Clone)]
pub struct BaselineFilter<'b> {
    entries: HashSet<&'b str>,
}

impl BaselineFilter<'_> {
    pub fn is_baselined(&self, violation: &Violation) -> bool {
        self.entries.contains(violation.fingerprint().as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::Baseline;
    use crate::kernel::violation::{Violation, ViolationKind};

    fn violation(file: &str, subject: Option<&str>) -> Violation {
        Violation {
            kind: ViolationKind::Import,
            rule_name: "r".to_owned(),
            message: "m".to_owned(),
            file: file.to_owned(),
            subject: subject.map(str::to_owned),
        }
    }

    #[test]
    fn a_baseline_is_its_fingerprints_once_each_sorted() {
        let violations = [
            violation("b.ts", None),
            violation("a.ts", Some("x")),
            violation("b.ts", None),
        ];
        let baseline = Baseline::of(&violations);
        assert_eq!(baseline.entries, ["import|r|a.ts|x", "import|r|b.ts|"]);
        assert_eq!(
            baseline.serialize(),
            "{\n  \"version\": 1,\n  \"entries\": [\n    \"import|r|a.ts|x\",\n    \"import|r|b.ts|\"\n  ]\n}\n"
        );
        assert_eq!(
            Baseline::default().serialize(),
            "{\n  \"version\": 1,\n  \"entries\": []\n}\n"
        );
    }

    #[test]
    fn decoding_is_lenient() {
        assert_eq!(Baseline::decode("not json"), Baseline::default());
        assert_eq!(Baseline::decode("[1]"), Baseline::default());
        assert_eq!(Baseline::decode(r#"{"entries": 3}"#), Baseline::default());
        assert_eq!(
            Baseline::decode(r#"{"version": 9, "entries": ["a", 1, null, "b"]}"#).entries,
            ["a", "b"]
        );
    }

    #[test]
    fn a_stale_entry_is_one_the_code_no_longer_produces() {
        let baseline = Baseline::decode(r#"{"entries": ["import|r|a.ts|", "import|r|gone.ts|"]}"#);
        let now = [violation("a.ts", None), violation("new.ts", None)];
        assert_eq!(baseline.stale_entries_of(&now), ["import|r|gone.ts|"]);
        assert_eq!(baseline.unbaselined(&now), [&now[1]]);
        assert!(baseline.carries(&now[0]));
    }

    #[test]
    fn parse_says_why_text_is_not_a_baseline() {
        use super::BaselineInvalid;
        assert_eq!(Baseline::parse("{"), Err(BaselineInvalid::NotJson));
        assert_eq!(Baseline::parse(""), Err(BaselineInvalid::NotJson));
        assert_eq!(Baseline::parse("[]"), Err(BaselineInvalid::NoEntries));
        assert_eq!(Baseline::parse("{}"), Err(BaselineInvalid::NoEntries));
        assert_eq!(
            Baseline::parse(r#"{"entries":"a"}"#),
            Err(BaselineInvalid::NoEntries)
        );
        assert_eq!(
            Baseline::parse(r#"{"entries":["a|b|c|d",7]}"#)
                .unwrap()
                .entries,
            ["a|b|c|d"]
        );
        assert_eq!(
            BaselineInvalid::NoEntries.to_string(),
            "it is not a baseline: it has no `entries` list"
        );
    }
}
