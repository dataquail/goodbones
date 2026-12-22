//! One file's imports as the policy judges them, specifier by specifier: what the whole-tree
//! pass (`Findings`) does not keep.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::modules::manifest::domain::rules::{Allowance, AllowanceKind};
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::evaluate::imports::{
    SelectedImportRule, evaluate_resolved_edge,
};
use goodbones_core::modules::policy::domain::evaluate::structure::required_siblings_of;
use goodbones_core::modules::policy::domain::imports::rules_selecting;
use goodbones_core::modules::policy::domain::patterns::{any_matches, matches_any};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::{DependencyKind, FileSystem, ModuleResolver, ResolvedTarget};
use indexmap::IndexMap;

use super::document::{
    AdmittedEdge, AdmittedExternal, AtlasEdge, AtlasExternal, AtlasRequirement, EdgeStatus, Refusal,
};

/// What one walked file's row of the atlas carries.
#[derive(Debug, Default)]
pub struct JudgedFile {
    pub import_rules: Vec<String>,
    pub requires: Vec<AtlasRequirement>,
    pub externals: Vec<AtlasExternal>,
    pub builtins: Vec<String>,
    /// One per target, in the order first imported.
    pub edges: Vec<AtlasEdge>,
    pub unresolved: Vec<UnresolvedEdge>,
}

/// The siblings the file owes, and whether each is there.
fn requirements_of(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    file: &str,
) -> Vec<AtlasRequirement> {
    policy
        .structure
        .parity
        .iter()
        .filter(|rule| any_matches(&rule.file, file) && !any_matches(&rule.file_not, file))
        .flat_map(|rule| {
            required_siblings_of(rule, file)
                .into_iter()
                .map(|sibling| AtlasRequirement {
                    present: file_system.exists(&sibling),
                    sibling,
                    rule: rule.name.clone(),
                })
        })
        .collect()
}

fn admits(one: &Allowance, captures: &[Option<String>], target: &ResolvedTarget) -> bool {
    match one.kind {
        AllowanceKind::External => {
            target.kind == DependencyKind::External
                && target.package.as_deref() == Some(one.entry.as_str())
        }
        AllowanceKind::Allow => one.pattern.as_ref().is_some_and(|pattern| {
            matches_any(std::slice::from_ref(pattern), captures, &target.path)
        }),
    }
}

/// The first entry of the allowlist in force that the target passes through.
fn admitted_by<'r>(
    allowlist: Option<&SelectedImportRule<'r>>,
    target: &ResolvedTarget,
) -> Option<&'r Allowance> {
    let (rule, captures) = allowlist?;
    rule.allowances
        .iter()
        .find(|one| admits(one, captures, target))
}

/// Judges every specifier of a walked file.
pub fn judge_file(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    file: &str,
    facts: &SourceFacts,
) -> JudgedFile {
    let selected = rules_selecting(&policy.import_rules, file);
    let allowlist = selected
        .iter()
        .find(|(rule, _)| rule.to.is_empty() && !rule.to_not.is_empty());
    let mut judged = JudgedFile {
        import_rules: selected.iter().map(|(rule, _)| rule.name.clone()).collect(),
        requires: requirements_of(policy, file_system, file),
        ..JudgedFile::default()
    };
    let mut edges: IndexMap<String, AtlasEdge> = IndexMap::new();
    let mut externals: IndexMap<String, AtlasExternal> = IndexMap::new();

    for specifier in &facts.specifiers {
        let target = match policy.resolver.resolve(file, specifier) {
            Ok(target) => target,
            Err(failure) => {
                if policy.config.resolve.unresolved.as_deref() != Some("off")
                    && !any_matches(&policy.ignore_unresolved, specifier)
                {
                    judged.unresolved.push(UnresolvedEdge {
                        file: file.to_owned(),
                        specifier: specifier.clone(),
                        detail: failure.detail,
                    });
                }
                continue;
            }
        };
        let refused = evaluate_resolved_edge(&selected, file, &target);
        let status = if !refused.is_empty() {
            EdgeStatus::Refused
        } else if allowlist.is_none() {
            EdgeStatus::Ungoverned
        } else {
            EdgeStatus::Allowed
        };
        match target.kind {
            DependencyKind::Builtin => {
                if !judged.builtins.contains(&target.path) {
                    judged.builtins.push(target.path);
                }
            }
            DependencyKind::External => {
                let package = target.package.as_ref().unwrap_or(&target.path);
                let held = externals
                    .entry(package.clone())
                    .or_insert_with(|| AtlasExternal {
                        package: package.clone(),
                        specifiers: Vec::new(),
                        status,
                        admitted_by: admitted_by(allowlist, &target).map(|one| AdmittedExternal {
                            node: one.node.clone(),
                            entry: one.entry.clone(),
                        }),
                    });
                held.specifiers.push(specifier.clone());
                if held.status != EdgeStatus::Refused {
                    held.status = status;
                }
            }
            DependencyKind::Local => {
                let held = edges
                    .entry(target.path.clone())
                    .or_insert_with(|| AtlasEdge {
                        from: file.to_owned(),
                        to: target.path.clone(),
                        specifiers: Vec::new(),
                        status,
                        admitted_by: admitted_by(allowlist, &target).map(|one| AdmittedEdge {
                            node: one.node.clone(),
                            entry: one.entry.clone(),
                            fragment: one.fragment.clone(),
                        }),
                        // Every specifier of one target is judged alike: a rule reads the target.
                        refused_by: refused
                            .iter()
                            .map(|one| Refusal {
                                rule: one.rule_name.clone(),
                                message: one.formatted_message(),
                            })
                            .collect(),
                    });
                held.specifiers.push(specifier.clone());
            }
        }
    }
    judged.edges = edges.into_values().collect();
    judged.externals = externals.into_values().collect();
    judged
}
