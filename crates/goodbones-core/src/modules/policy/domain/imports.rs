//! The `imports` family, compiled. Evaluation over a walked tree is #166's.

use std::collections::BTreeSet;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{
    Allowance, ImportProbe, ImportProbeTarget, ImportRule,
};
use crate::modules::policy::domain::patterns::{
    compile_patterns, first_from_match, sources_of, target_allowed, validate_target_patterns,
};
use crate::ports::{DependencyKind, ResolvedTarget};

#[derive(Debug, Clone)]
pub struct CompiledImportRule {
    pub name: String,
    /// The name built from the rule's place, which its `name` is unless it has an `id`.
    pub place: String,
    /// The tree node that states it over its own files.
    pub node: Option<String>,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<JsRegex>,
    /// Source strings: a `$n` is substituted from the `from` match before compiling.
    pub to: Vec<String>,
    pub to_not: Vec<String>,
    pub externals: BTreeSet<String>,
    pub allowances: Vec<Allowance>,
    pub dependency_kind: Option<DependencyKind>,
    pub probe: ImportProbe,
}

pub fn compile_import_rule(rule: &ImportRule) -> Result<CompiledImportRule, PatternInvalid> {
    let from = compile_patterns(&rule.name, "from", Some(&rule.from))?;
    let from_not = compile_patterns(&rule.name, "fromNot", rule.from_not.as_ref())?;
    validate_target_patterns(
        &rule.name,
        &[("to", rule.to.as_ref()), ("toNot", rule.to_not.as_ref())],
    )?;
    Ok(CompiledImportRule {
        name: rule.name.clone(),
        place: rule.place.clone().unwrap_or_else(|| rule.name.clone()),
        node: rule.node.clone(),
        message: rule.message.clone(),
        from,
        from_not,
        to: sources_of(rule.to.as_ref()),
        to_not: sources_of(rule.to_not.as_ref()),
        externals: rule.externals.iter().flatten().cloned().collect(),
        allowances: rule.allowances.clone().unwrap_or_default(),
        dependency_kind: rule.dependency_kind,
        probe: rule.probe.clone(),
    })
}

pub fn compile_import_rules(
    rules: &[ImportRule],
) -> Result<Vec<CompiledImportRule>, PatternInvalid> {
    rules.iter().map(compile_import_rule).collect()
}

/// Whether the rule reports this target, given the importer's captures.
pub fn reports(
    rule: &CompiledImportRule,
    captures: &[Option<String>],
    target: &ResolvedTarget,
) -> bool {
    if rule.dependency_kind.is_some_and(|kind| kind != target.kind) {
        return false;
    }
    if target.kind == DependencyKind::External
        && target
            .package
            .as_ref()
            .is_some_and(|package| rule.externals.contains(package))
    {
        return false;
    }
    target_allowed(&rule.to, &rule.to_not, captures, &target.path)
}

pub fn probe_target_of(to: &ImportProbeTarget) -> ResolvedTarget {
    match to {
        ImportProbeTarget::Local(path) => ResolvedTarget {
            path: path.clone(),
            kind: DependencyKind::Local,
            package: None,
        },
        ImportProbeTarget::External { external } => ResolvedTarget {
            path: external.clone(),
            kind: DependencyKind::External,
            package: Some(external.clone()),
        },
        ImportProbeTarget::Builtin { builtin } => ResolvedTarget {
            path: builtin.clone(),
            kind: DependencyKind::Builtin,
            package: None,
        },
    }
}

/// Every rule must report its own probe.
pub fn rules_failing_their_probe(rules: &[CompiledImportRule]) -> Vec<&CompiledImportRule> {
    rules
        .iter()
        .filter(
            |rule| match first_from_match(&rule.from, &rule.from_not, &rule.probe.from) {
                None => true,
                Some(captures) => !reports(rule, &captures, &probe_target_of(&rule.probe.to)),
            },
        )
        .collect()
}

/// The rules whose `from` side selects this file, with the importer's captures.
pub fn rules_selecting<'r>(
    rules: &'r [CompiledImportRule],
    importer: &str,
) -> Vec<(&'r CompiledImportRule, Vec<Option<String>>)> {
    rules
        .iter()
        .filter_map(|rule| {
            first_from_match(&rule.from, &rule.from_not, importer).map(|captures| (rule, captures))
        })
        .collect()
}
