//! How much of an allowlist is used (`packages/core/src/core/slack.ts`). Coverage says how many
//! files an allowlist reaches; slack is the allowances no observed edge passes through, the
//! signature of an allowlist widened to make a build green.

use std::collections::{BTreeSet, HashSet};

use indexmap::IndexMap;

use crate::modules::manifest::domain::rules::{Allowance, AllowanceKind};
use crate::modules::policy::domain::coverage::{allowance_kind_str, vacant_nodes_of};
use crate::modules::policy::domain::edges::ObservedEdge;
use crate::modules::policy::domain::imports::CompiledImportRule;
use crate::modules::policy::domain::patterns::{first_from_match, matches_any};
use crate::modules::policy::domain::report::{SnapshotConcentration, SnapshotSlack};
use crate::ports::{DependencyKind, ResolvedTarget};

/// Slack and concentration, as `slackOf` returns them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlackReport {
    pub slack: Vec<SnapshotSlack>,
    pub concentration: Vec<SnapshotConcentration>,
}

fn key_of(node: &str, kind: AllowanceKind, entry: &str) -> String {
    format!("{node} {} {entry}", allowance_kind_str(kind))
}

/// Whether one edge, from a file the rule selects, passes through this entry.
fn uses(allowance: &Allowance, captures: &[Option<String>], target: &ResolvedTarget) -> bool {
    match allowance.kind {
        AllowanceKind::External => {
            target.kind == DependencyKind::External
                && target.package.as_deref() == Some(allowance.entry.as_str())
        }
        AllowanceKind::Allow => allowance.pattern.as_ref().is_some_and(|pattern| {
            matches_any(std::slice::from_ref(pattern), captures, &target.path)
        }),
    }
}

/// One entry as one place wrote it: a node, or a fragment N nodes pulled in with `use`.
struct Declared<'r> {
    node: &'r str,
    kind: AllowanceKind,
    entry: &'r str,
    fragment: Option<&'r str>,
    /// The non-vacant nodes that declared it.
    at: BTreeSet<&'r str>,
}

/// `slackOf`: every allowance no edge uses, in the order the manifest declared them, keyed by
/// where it was written. A fragment's entry is slack only when no node granted it uses it; used
/// at some and not others, it is concentration. A vacant node contributes to neither.
pub fn slack_of(
    rules: &[CompiledImportRule],
    edges: &[ObservedEdge],
    files: &[String],
) -> SlackReport {
    let vacant = vacant_nodes_of(rules, files);

    let mut declared: IndexMap<String, Declared<'_>> = IndexMap::new();
    for rule in rules {
        for allowance in &rule.allowances {
            if vacant.contains(&allowance.node) {
                continue;
            }
            let kind = allowance_kind_str(allowance.kind);
            let key = match &allowance.fragment {
                None => format!("node {} {kind} {}", allowance.node, allowance.entry),
                Some(fragment) => format!("use {fragment} {kind} {}", allowance.entry),
            };
            declared
                .entry(key)
                .or_insert_with(|| Declared {
                    node: allowance.fragment.as_deref().unwrap_or(&allowance.node),
                    kind: allowance.kind,
                    entry: &allowance.entry,
                    fragment: allowance.fragment.as_deref(),
                    at: BTreeSet::new(),
                })
                .at
                .insert(&allowance.node);
        }
    }

    let mut used: HashSet<String> = HashSet::new();
    for edge in edges {
        for rule in rules {
            if rule.allowances.is_empty() {
                continue;
            }
            let Some(captures) = first_from_match(&rule.from, &rule.from_not, &edge.importer)
            else {
                continue;
            };
            for allowance in &rule.allowances {
                if uses(allowance, &captures, &edge.target) {
                    used.insert(key_of(&allowance.node, allowance.kind, &allowance.entry));
                }
            }
        }
    }

    let mut report = SlackReport::default();
    for group in declared.values() {
        let used_at = group
            .at
            .iter()
            .filter(|node| used.contains(&key_of(node, group.kind, group.entry)))
            .count();
        match group.fragment {
            None => {
                if used_at == 0 {
                    report.slack.push(SnapshotSlack {
                        node: group.node.to_owned(),
                        kind: group.kind,
                        entry: group.entry.to_owned(),
                        fragment: None,
                        of: None,
                    });
                }
            }
            Some(fragment) => {
                let of = group.at.len();
                if used_at == 0 {
                    report.slack.push(SnapshotSlack {
                        node: group.node.to_owned(),
                        kind: group.kind,
                        entry: group.entry.to_owned(),
                        fragment: Some(fragment.to_owned()),
                        of: Some(of),
                    });
                } else if used_at < of {
                    report.concentration.push(SnapshotConcentration {
                        fragment: fragment.to_owned(),
                        kind: group.kind,
                        entry: group.entry.to_owned(),
                        used_at,
                        of,
                    });
                }
            }
        }
    }
    report
}

/// A fragment entry is concentrated when it is used at fewer than half the nodes granted it: the
/// text report's threshold, and the ceiling's.
pub fn is_concentrated(one: &SnapshotConcentration) -> bool {
    one.used_at * 2 < one.of
}
