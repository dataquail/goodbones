//! One file's imports as the policy judges them, specifier by specifier: what the whole-tree
//! pass (`Findings`) does not keep.

use goodbones_core::kernel::facts::SourceFacts;
use goodbones_core::modules::manifest::domain::rules::{Allowance, AllowanceKind};
use goodbones_core::modules::policy::domain::edges::UnresolvedEdge;
use goodbones_core::modules::policy::domain::evaluate::imports::{
    SelectedImportRule, evaluate_resolved_edge,
};
use goodbones_core::modules::policy::domain::evaluate::structure::{Texts, is_there};
use goodbones_core::modules::policy::domain::imports::{is_allowlist, rules_selecting};
use goodbones_core::modules::policy::domain::patterns::{any_matches, matches_source};
use goodbones_core::modules::policy::domain::structure::{owes, required_siblings_of};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::ports::{DependencyKind, FileSystem, ModuleResolver, ResolvedTarget};
use indexmap::IndexMap;

use super::document::{
    AdmittedEdge, AdmittedExternal, AtlasEdge, AtlasExternal, AtlasRequirement, EdgeStatus, Refusal,
};

/// What the atlas carries of one walked file.
#[derive(Debug, Default)]
pub struct JudgedFile {
    pub import_rules: Vec<String>,
    pub requires: Vec<AtlasRequirement>,
    /// By package.
    pub externals: IndexMap<String, AtlasExternal>,
    pub builtins: Vec<String>,
    /// By target, in the order first imported.
    edges: IndexMap<String, AtlasEdge>,
}

/// Every walked file once, in the order first walked.
#[derive(Debug, Default)]
pub struct JudgedFiles(IndexMap<String, JudgedFile>);

impl JudgedFiles {
    /// Judges a file's specifiers, and answers those that did not resolve. One under two roots is
    /// judged for each, into the same place, so it still has one edge a target.
    pub fn judge(
        &mut self,
        policy: &LoadedPolicy<'_>,
        file_system: &dyn FileSystem,
        texts: &Texts<'_>,
        file: &str,
        facts: &SourceFacts,
    ) -> Vec<UnresolvedEdge> {
        let held = self.0.entry(file.to_owned()).or_default();
        judge_file(policy, (file_system, texts), file, facts, held)
    }

    pub fn of(&self, file: &str) -> Option<&JudgedFile> {
        self.0.get(file)
    }

    pub fn into_edges(self) -> Vec<AtlasEdge> {
        let files = self.0.into_values();
        files.flat_map(|one| one.edges.into_values()).collect()
    }
}

/// The siblings the file owes, and whether each is there.
fn requirements_of(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    texts: &Texts<'_>,
    file: &str,
) -> Vec<AtlasRequirement> {
    policy
        .structure
        .parity
        .iter()
        .filter(|rule| owes(rule, file))
        .flat_map(|rule| {
            required_siblings_of(rule, file).into_iter().map(|sibling| {
                let present = is_there(rule, file_system, &sibling);
                let content = rule.content.as_ref().filter(|_| present);
                AtlasRequirement {
                    present,
                    holds: content.map(|regex| texts.holds(regex, &sibling)),
                    sibling,
                    rule: rule.name.clone(),
                }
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
        AllowanceKind::Allow => one
            .pattern
            .as_ref()
            .is_some_and(|pattern| matches_source(pattern, captures, &target.path)),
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

fn judge_file(
    policy: &LoadedPolicy<'_>,
    (file_system, texts): (&dyn FileSystem, &Texts<'_>),
    file: &str,
    facts: &SourceFacts,
    judged: &mut JudgedFile,
) -> Vec<UnresolvedEdge> {
    let selected = rules_selecting(&policy.import_rules, file);
    let allowlist = selected.iter().find(|(rule, _)| is_allowlist(rule));
    judged.import_rules = selected.iter().map(|(rule, _)| rule.name.clone()).collect();
    judged.requires = requirements_of(policy, file_system, texts, file);
    let mut unresolved = Vec::new();

    for specifier in &facts.specifiers {
        let target = match policy.resolver.resolve(file, specifier) {
            Ok(target) => target,
            Err(failure) => {
                if policy.config.resolve.unresolved.as_deref() != Some("off")
                    && !any_matches(&policy.ignore_unresolved, specifier)
                {
                    unresolved.push(UnresolvedEdge {
                        file: file.to_owned(),
                        specifier: specifier.clone(),
                        detail: failure.detail,
                    });
                }
                continue;
            }
        };
        let refused = evaluate_resolved_edge(&selected, file, &target, facts.pulled(specifier));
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
                let held =
                    judged
                        .externals
                        .entry(package.clone())
                        .or_insert_with(|| AtlasExternal {
                            package: package.clone(),
                            specifiers: Vec::new(),
                            status,
                            admitted_by: admitted_by(allowlist, &target).map(|one| {
                                AdmittedExternal {
                                    node: one.node.clone(),
                                    entry: one.entry.clone(),
                                }
                            }),
                        });
                held.specifiers.push(specifier.clone());
                if held.status != EdgeStatus::Refused {
                    held.status = status;
                }
            }
            DependencyKind::Local => {
                let held = judged
                    .edges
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
                        refused_by: Vec::new(),
                    });
                held.specifiers.push(specifier.clone());
                // Two specifiers of one target pull names of their own, and a rule may judge those.
                if status == EdgeStatus::Refused {
                    held.status = status;
                }
                for one in &refused {
                    let refusal = Refusal {
                        rule: one.rule_name.clone(),
                        message: one.formatted_message(),
                    };
                    if !held.refused_by.contains(&refusal) {
                        held.refused_by.push(refusal);
                    }
                }
            }
        }
    }
    unresolved
}
