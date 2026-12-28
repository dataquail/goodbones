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

/// What the family's rules report of a workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestFindings {
    pub violations: Vec<Violation>,
    /// What was found again where one of `violations` says it already, as `Findings::repeated` is.
    pub repeated: Vec<Violation>,
}

/// One violation per rule, file and subject, since that is what a fingerprint tells apart: a
/// crate taking a dependency twice, or wrongly in two ways, is one violation saying both.
pub fn violations_of(findings: Vec<Finding>) -> ManifestFindings {
    type Key = (String, String, Option<String>);
    let mut merged: IndexMap<Key, (String, Vec<String>)> = IndexMap::new();
    let mut repeated = Vec::new();
    for one in findings {
        let key = (one.rule, one.file, one.subject);
        if merged.contains_key(&key) {
            let (rule_name, file, subject) = key.clone();
            repeated.push(violation_of(
                rule_name,
                file,
                subject,
                &one.message,
                &one.detail,
            ));
        }
        let (_, details) = merged
            .entry(key)
            .or_insert_with(|| (one.message, Vec::new()));
        if !details.contains(&one.detail) {
            details.push(one.detail);
        }
    }
    let violations = merged
        .into_iter()
        .map(|((rule_name, file, subject), (message, details))| {
            violation_of(rule_name, file, subject, &message, &details.join("; "))
        })
        .collect();
    ManifestFindings {
        violations,
        repeated,
    }
}

fn violation_of(
    rule_name: String,
    file: String,
    subject: Option<String>,
    message: &str,
    details: &str,
) -> Violation {
    Violation {
        kind: ViolationKind::Cargo,
        rule_name,
        message: format!("{} ({details})", message.trim_end()),
        file,
        subject,
    }
}
