//! What one `Cargo.toml` may say, before it says it.

use goodbones_core::kernel::paths;

use crate::modules::manifests::domain::policy::{
    Allowlist, Captures, CargoPolicy, List, NamePattern,
};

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

fn written(names: &[NamePattern]) -> String {
    let names: Vec<&str> = names.iter().map(|one| one.written.as_str()).collect();
    names.join(", ")
}

fn explain(rule: &Allowlist, captures: &Captures, out: &mut ManifestExplanation) {
    let render = |text: &str| rule.selector.render(text, captures);
    let withheld = |package: &str| {
        rule.only_for(captures, package)
            .iter()
            .any(|(capture, values)| {
                !values.contains(&rule.selector.value(captures, capture).unwrap_or_default())
            })
    };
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
                grant.name.is_glob() || !withheld(&render(&grant.name.written))
            })
            .map(|grant| render(&grant.name.written))
            .collect();
        if !entries.is_empty() {
            out.takes.push((list.key(), entries));
        }
    }
    for only in &rule.only {
        // Beside a glob, what `only` withholds is not seen to be missing from the list.
        let dependency = render(&only.dependency.written);
        let literal = rule
            .grants
            .iter()
            .any(|one| !one.name.is_glob() && one.name.written == dependency);
        if !literal && (only.dependency.is_glob() || withheld(&dependency)) {
            for (capture, values) in &only.under {
                let values: Vec<&str> = values.iter().map(|(one, _)| one.as_str()).collect();
                out.conditions.push(format!(
                    "{dependency}: only where {capture} is {}",
                    values.join(", ")
                ));
            }
        }
    }
    for one in &rule.optional {
        out.conditions.push(format!(
            "{}: only as an optional dependency of feature {}",
            render(&one.dependency.written),
            written(&one.features)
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
        if let Some(captures) = rule.selector.select(dir) {
            // The entries that share an `id` are one rule.
            let said = (rule.name.clone(), rule.message.clone());
            if !out.rules.contains(&said) {
                out.rules.push(said);
            }
            out.conditions.push(format!(
                "{}: without feature {}",
                rule.selector.render(&rule.dependency.written, &captures),
                written(&rule.forbid)
            ));
        }
    }
    for rule in &policy.cfgs {
        if rule.select(dir).is_some() {
            let said = (rule.name.clone(), rule.message.clone());
            if !out.rules.contains(&said) {
                out.rules.push(said);
            }
            if !rule.forbid.is_empty() {
                out.conditions.push(format!(
                    "no `[target.'cfg(…)']` table that asks for {}",
                    written(&rule.forbid)
                ));
            }
            if rule.triples {
                let said = "no `[target.<triple>]` table, whichever the triple";
                out.conditions.push(said.to_owned());
            }
        }
    }
    (!out.rules.is_empty()).then_some(out)
}
