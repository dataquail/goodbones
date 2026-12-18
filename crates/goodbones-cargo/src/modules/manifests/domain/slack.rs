//! Grants no crate uses: the signature of an allowlist widened to make a build green. Judged
//! over the whole workspace and keyed by where a grant was written, as the core's slack is, so
//! an entry a fragment shares is slack only when no node it reaches uses it.

use std::collections::BTreeSet;

use indexmap::IndexMap;

use crate::modules::manifests::domain::allowlist::may_admit;
use crate::modules::manifests::domain::finding::Finding;
use crate::modules::manifests::domain::policy::{Allowlist, Captures, CargoPolicy, Grant, Written};
use crate::modules::manifests::domain::workspace::{CargoCrate, CargoWorkspace};

/// One grant as one place wrote it.
#[derive(PartialEq, Eq, Hash)]
struct Key {
    /// A fragment by its name, or a node by its own.
    place: Result<String, String>,
    what: String,
}

#[derive(Default)]
struct Declared {
    /// The nodes that wrote it.
    at: BTreeSet<String>,
    /// Whether any crate it reaches takes a dependency. One reaching none is vacant, not slack.
    live: bool,
    used: bool,
}

/// A grant is used by a dependency it admits, a dev grant only where no normal one already does.
fn uses(rule: &Allowlist, grant: &Grant, krate: &CargoCrate, captures: &Captures) -> bool {
    krate.dependencies.iter().any(|dependency| {
        may_admit(grant.list, dependency)
            && grant.name.matches(captures, &dependency.package)
            && !(grant.list.is_dev()
                && rule.grants.iter().any(|other| {
                    !other.list.is_dev()
                        && may_admit(other.list, dependency)
                        && other.name.matches(captures, &dependency.package)
                }))
    })
}

struct Report {
    declared: IndexMap<Key, Declared>,
}

impl Report {
    fn note(&mut self, written: &Written, what: String, live: bool, used: bool) {
        let place = match &written.fragment {
            Some(fragment) => Ok(fragment.clone()),
            None => Err(written.node.clone()),
        };
        let entry = self.declared.entry(Key { place, what }).or_default();
        entry.at.insert(written.node.clone());
        entry.live |= live;
        entry.used |= used;
    }
}

pub fn slack_findings(policy: &CargoPolicy, workspace: &CargoWorkspace) -> Vec<Finding> {
    let Some(slack) = &policy.slack else {
        return Vec::new();
    };
    let mut report = Report {
        declared: IndexMap::new(),
    };
    for rule in &policy.allowlists {
        let crates: Vec<(&CargoCrate, Captures)> = workspace
            .crates
            .iter()
            .filter(|one| one.member)
            .filter_map(|one| Some((one, rule.selector.select(&one.dir)?)))
            .collect();
        let live = crates.iter().any(|(one, _)| !one.dependencies.is_empty());
        for grant in &rule.grants {
            let used = crates
                .iter()
                .any(|(one, captures)| uses(rule, grant, one, captures));
            report.note(
                &grant.written,
                format!("{} {}", grant.list.key(), quote(&grant.name.written)),
                live,
                used,
            );
        }
        for (dependency, only) in &rule.only {
            let taken_under = |capture: &str, value: Option<&str>| {
                crates.iter().any(|(one, captures)| {
                    value.is_none_or(|value| rule.selector.value(captures, capture) == Some(value))
                        && one
                            .dependencies
                            .iter()
                            .any(|dep| dep.package == *dependency)
                })
            };
            for (capture, values) in &only.under {
                // Taken by no crate at all, the grant itself is the slack.
                let live = live && taken_under(capture, None);
                for (value, written) in values {
                    report.note(
                        written,
                        format!(
                            "only {} under {capture} {}",
                            quote(dependency),
                            quote(value)
                        ),
                        live,
                        taken_under(capture, Some(value)),
                    );
                }
            }
        }
    }
    let unused: Vec<Finding> = report
        .declared
        .into_iter()
        .filter(|(_, one)| one.live && !one.used)
        .map(|(Key { place, what }, one)| {
            let (subject, detail) = match place {
                Err(node) => {
                    let subject = format!("{node}: {what}");
                    (subject.clone(), format!("{subject}, which no crate uses"))
                }
                Ok(fragment) => {
                    let subject = format!("{fragment}: {what}");
                    let nodes = one.at.len();
                    let detail = format!(
                        "{subject} (via use, at {nodes} node{}), which no crate uses",
                        if nodes == 1 { "" } else { "s" }
                    );
                    (subject, detail)
                }
            };
            Finding {
                rule: "cargo/slack".to_owned(),
                message: slack.message.clone(),
                detail,
                file: policy.policy_file.clone(),
                subject: Some(subject),
            }
        })
        .collect();
    #[allow(clippy::cast_precision_loss)]
    let over = unused.len() as f64 > slack.ceiling;
    if over { unused } else { Vec::new() }
}

fn quote(text: &str) -> String {
    format!("\"{text}\"")
}
