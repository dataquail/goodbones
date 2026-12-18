//! What one `Cargo.toml` may say, before it says it.

use goodbones_core::kernel::paths;

use crate::modules::manifests::domain::policy::{Allowlist, Captures, CargoPolicy, List};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestExplanation {
    /// Each rule that judges it, and its message.
    pub rules: Vec<(String, String)>,
    /// The name its package must have.
    pub package: Vec<String>,
    /// Each list and what it grants, the folder's captures filled in.
    pub takes: Vec<(&'static str, Vec<String>)>,
    /// What narrows a grant, or forbids a feature, in words.
    pub conditions: Vec<String>,
}

fn explain(rule: &Allowlist, captures: &Captures, out: &mut ManifestExplanation) {
    let render = |text: &str| rule.selector.render(text, captures);
    out.rules.push((rule.name.clone(), rule.message.clone()));
    out.package
        .extend(rule.package.as_ref().map(|one| render(&one.written)));
    if rule.grants.is_empty() {
        out.conditions.push("takes no dependency".to_owned());
    }
    for list in List::ALL {
        let entries: Vec<String> = rule
            .grants
            .iter()
            .filter(|grant| grant.list == list)
            .filter(|grant| {
                // A grant its `only` withholds from this folder is not one this crate has.
                rule.only.get(&grant.name.written).is_none_or(|only| {
                    only.under.iter().all(|(capture, values)| {
                        let value = rule.selector.value(captures, capture);
                        values.iter().any(|(one, _)| Some(one.as_str()) == value)
                    })
                })
            })
            .map(|grant| render(&grant.name.written))
            .collect();
        if !entries.is_empty() {
            out.takes.push((list.key(), entries));
        }
    }
    for (dependency, features) in &rule.optional {
        out.conditions.push(format!(
            "{dependency}: only as an optional dependency of feature {}",
            features.join(", ")
        ));
    }
}

/// `None` for a file that is no `Cargo.toml`, or one no rule judges.
pub fn explain_manifest_use_case(policy: &CargoPolicy, file: &str) -> Option<ManifestExplanation> {
    if paths::basename(file) != "Cargo.toml" {
        return None;
    }
    let dir = file.strip_suffix("Cargo.toml")?.trim_end_matches('/');
    let mut out = ManifestExplanation::default();
    for rule in &policy.allowlists {
        if let Some(captures) = rule.selector.select(dir) {
            explain(rule, &captures, &mut out);
        }
    }
    for rule in &policy.features {
        if rule.selector.select(dir).is_some() {
            out.rules.push((rule.name.clone(), rule.message.clone()));
            out.conditions.push(format!(
                "{}: without feature {}",
                rule.dependency,
                rule.forbid.join(", ")
            ));
        }
    }
    (!out.rules.is_empty()).then_some(out)
}
