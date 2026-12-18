//! The `exports` family, compiled. Evaluation over import edges is #166's.

use std::collections::BTreeSet;

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{Binding, BindingKind};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::rules::{ExportProbe, ExportRule};
use crate::modules::policy::domain::patterns::{
    compile_patterns, first_from_match, sources_of, target_allowed, validate_target_patterns,
};
use crate::ports::{ExportFix, FactExtractor};

#[derive(Debug, Clone)]
pub struct CompiledExportRule {
    pub name: String,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<JsRegex>,
    pub to: Vec<String>,
    pub to_not: Vec<String>,
    pub symbols: Option<BTreeSet<String>>,
    pub kinds: Vec<BindingKind>,
    pub fix: Option<ExportFix>,
    pub probe: ExportProbe,
}

pub fn compile_export_rule(rule: &ExportRule) -> Result<CompiledExportRule, PatternInvalid> {
    let from = compile_patterns(&rule.name, "from", Some(&rule.from))?;
    let from_not = compile_patterns(&rule.name, "fromNot", rule.from_not.as_ref())?;
    validate_target_patterns(
        &rule.name,
        &[("to", Some(&rule.to)), ("toNot", rule.to_not.as_ref())],
    )?;
    Ok(CompiledExportRule {
        name: rule.name.clone(),
        message: rule.message.clone(),
        from,
        from_not,
        to: sources_of(Some(&rule.to)),
        to_not: sources_of(rule.to_not.as_ref()),
        symbols: rule
            .symbols
            .as_ref()
            .map(|list| list.iter().cloned().collect()),
        kinds: rule
            .kinds
            .clone()
            .unwrap_or_else(|| vec![BindingKind::Named]),
        fix: rule.fix,
        probe: rule.probe.clone(),
    })
}

pub fn compile_export_rules(
    rules: &[ExportRule],
) -> Result<Vec<CompiledExportRule>, PatternInvalid> {
    rules.iter().map(compile_export_rule).collect()
}

pub fn covers(rule: &CompiledExportRule, binding: &Binding) -> bool {
    rule.kinds.contains(&binding.kind)
        && rule
            .symbols
            .as_ref()
            .is_none_or(|symbols| symbols.contains(&binding.symbol))
}

pub fn export_rules_failing_their_probe<'r>(
    rules: &'r [CompiledExportRule],
    extractor: &dyn FactExtractor,
) -> Vec<&'r CompiledExportRule> {
    rules
        .iter()
        .filter(|rule| {
            let Some(captures) = first_from_match(&rule.from, &rule.from_not, &rule.probe.from)
            else {
                return true;
            };
            if !target_allowed(&rule.to, &rule.to_not, &captures, &rule.probe.to) {
                return true;
            }
            match &rule.probe.source {
                None => !covers(
                    rule,
                    &Binding {
                        symbol: rule.probe.symbol.clone(),
                        kind: rule.probe.kind.unwrap_or(BindingKind::Named),
                        local: None,
                    },
                ),
                Some(source) => {
                    let facts = extractor.facts_of(&rule.probe.from, source);
                    !facts
                        .bindings
                        .values()
                        .flatten()
                        .any(|binding| binding.symbol == rule.probe.symbol && covers(rule, binding))
                }
            }
        })
        .collect()
}

pub fn export_rules_selecting<'r>(
    rules: &'r [CompiledExportRule],
    importer: &str,
) -> Vec<(&'r CompiledExportRule, Vec<Option<String>>)> {
    rules
        .iter()
        .filter_map(|rule| {
            first_from_match(&rule.from, &rule.from_not, importer).map(|captures| (rule, captures))
        })
        .collect()
}
