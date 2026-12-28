//! The `exports` family, compiled. Evaluation over import edges is #166's.

use crate::kernel::errors::PatternInvalid;
use crate::kernel::facts::{Binding, BindingKind};
use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::filters::Filters;
use crate::modules::manifest::domain::glob::{CaptureIndex, anchored, referring_source};
use crate::modules::manifest::domain::rules::{ExportProbe, ExportRule};
use crate::modules::policy::domain::patterns::{
    Captures, Pattern, any_matches, compile_filled, compile_pattern, compile_patterns,
    first_from_match, target_allowed,
};
use crate::ports::{ExportFix, FactExtractor};

#[derive(Debug, Clone)]
pub struct CompiledExportRule {
    pub name: String,
    pub message: String,
    pub from: Vec<JsRegex>,
    pub from_not: Vec<Pattern>,
    pub to: Vec<Pattern>,
    pub to_not: Vec<Pattern>,
    pub symbols: Option<Vec<JsRegex>>,
    pub kinds: Vec<BindingKind>,
    pub fix: Option<ExportFix>,
    pub probe: ExportProbe,
}

/// Each symbol as a pattern: a glob over one name, but for `*` alone, which is the name that a
/// namespace import has.
fn compile_symbols(rule_name: &str, symbols: &[String]) -> Result<Vec<JsRegex>, PatternInvalid> {
    let source = |one: &String| {
        if one == "*" {
            return Ok(anchored(r"\*"));
        }
        referring_source(one, &CaptureIndex::new(), Filters::default())
            .map(|source| anchored(&source))
            .map_err(|error| PatternInvalid {
                rule_name: rule_name.to_owned(),
                field: "symbols".to_owned(),
                pattern: one.clone(),
                detail: error.to_string(),
            })
    };
    symbols
        .iter()
        .map(|one| compile_pattern(rule_name, "symbols", &source(one)?))
        .collect()
}

pub fn compile_export_rule(rule: &ExportRule) -> Result<CompiledExportRule, PatternInvalid> {
    let from = compile_patterns(&rule.name, "from", Some(&rule.from))?;
    let from_not = compile_filled(&rule.name, "fromNot", rule.from_not.as_ref())?;
    Ok(CompiledExportRule {
        name: rule.name.clone(),
        message: rule.message.clone(),
        from,
        from_not,
        to: compile_filled(&rule.name, "to", Some(&rule.to))?,
        to_not: compile_filled(&rule.name, "toNot", rule.to_not.as_ref())?,
        symbols: rule
            .symbols
            .as_ref()
            .map(|list| compile_symbols(&rule.name, list))
            .transpose()?,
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
            .is_none_or(|symbols| any_matches(symbols, &binding.symbol))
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
                        path: None,
                        glob: false,
                        declares: false,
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
) -> Vec<(&'r CompiledExportRule, Captures)> {
    rules
        .iter()
        .filter_map(|rule| {
            first_from_match(&rule.from, &rule.from_not, importer).map(|captures| (rule, captures))
        })
        .collect()
}
