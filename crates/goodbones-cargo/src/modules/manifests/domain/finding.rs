//! What a rule of the family reports, before it is a `Violation`.

use goodbones_core::kernel::violation::{Violation, ViolationKind};
use indexmap::IndexMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub rule: String,
    /// What the policy says.
    pub message: String,
    /// What the manifest did.
    pub detail: String,
    pub file: String,
    pub subject: Option<String>,
}

/// One violation per rule, file and subject, since that is what a fingerprint tells apart: a
/// crate taking a dependency twice, or wrongly in two ways, is one violation saying both.
pub fn violations_of(findings: Vec<Finding>) -> Vec<Violation> {
    type Key = (String, String, Option<String>);
    let mut merged: IndexMap<Key, (String, Vec<String>)> = IndexMap::new();
    for one in findings {
        let (_, details) = merged
            .entry((one.rule, one.file, one.subject))
            .or_insert_with(|| (one.message, Vec::new()));
        if !details.contains(&one.detail) {
            details.push(one.detail);
        }
    }
    merged
        .into_iter()
        .map(
            |((rule_name, file, subject), (message, details))| Violation {
                kind: ViolationKind::Cargo,
                rule_name,
                message: format!("{} ({})", message.trim_end(), details.join("; ")),
                file,
                subject,
            },
        )
        .collect()
}
