//! The verdict of a policy's rules on an import or a shape nobody wrote. Every judgement is an
//! evaluator's: what is here hands one its question.

use std::collections::BTreeSet;

use crate::kernel::errors::ImportUnresolved;
use crate::kernel::facts::Binding;
use crate::kernel::violation::Violation;
use crate::modules::expectations::domain::expectations::{GraphExpectation, Verdict};
use crate::modules::manifest::domain::rules::GraphProbe;
use crate::modules::policy::domain::evaluate::exports::evaluate_selected_bindings;
use crate::modules::policy::domain::evaluate::imports::evaluate_resolved_edge;
use crate::modules::policy::domain::exports::{CompiledExportRule, export_rules_selecting};
use crate::modules::policy::domain::graph::{
    CompiledGraph, evaluate_cycles, evaluate_orphans, evaluate_reach, graph_of,
};
use crate::modules::policy::domain::imports::{CompiledImportRule, rules_selecting};
use crate::ports::{ModuleResolver, ResolvedTarget};

/// What the rules said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgement {
    pub refused_by: Vec<Violation>,
    /// The rules that were asked because they select the importing file. `None` for a shape,
    /// which every graph rule is asked about.
    pub selected_by: Option<Vec<String>>,
}

impl Judgement {
    pub fn verdict(&self) -> Verdict {
        if self.refused_by.is_empty() {
            Verdict::Allowed
        } else {
            Verdict::Refused
        }
    }

    /// Whether the rules said what was expected, and through the rule `by` names.
    pub fn holds(&self, expect: Verdict, by: Option<&str>) -> bool {
        self.verdict() == expect
            && by.is_none_or(|rule| self.refused_by.iter().any(|one| one.rule_name == rule))
    }
}

/// Every import resolves to the one target stated.
struct Stated<'t>(&'t ResolvedTarget);

impl ModuleResolver for Stated<'_> {
    fn resolve(&self, _: &str, _: &str) -> Result<ResolvedTarget, ImportUnresolved> {
        Ok(self.0.clone())
    }
}

/// An import of `target` from `from`, which takes `binding` when one is stated.
pub fn judge_import(
    imports: &[CompiledImportRule],
    exports: &[CompiledExportRule],
    from: &str,
    target: &ResolvedTarget,
    binding: Option<Binding>,
) -> Result<Judgement, ImportUnresolved> {
    let selected = rules_selecting(imports, from);
    let mut names: Vec<String> = selected.iter().map(|(rule, _)| rule.name.clone()).collect();
    let mut refused_by = evaluate_resolved_edge(&selected, from, target);
    if let Some(binding) = binding {
        let selected = export_rules_selecting(exports, from);
        names.extend(selected.iter().map(|(rule, _)| rule.name.clone()));
        let found =
            evaluate_selected_bindings(&selected, &Stated(target), from, &target.path, &[binding])?;
        refused_by.extend(found.into_iter().map(|one| one.violation));
    }
    Ok(Judgement {
        refused_by,
        selected_by: Some(names),
    })
}

/// A shape, as a graph rule's own probe is judged, but for the orphans: only the files listed
/// are asked about, since a small graph's first file is imported by nothing.
pub fn judge_graph(rules: &CompiledGraph, shape: &GraphExpectation) -> Judgement {
    let graph = graph_of(&GraphProbe {
        edges: shape
            .edges
            .iter()
            .flat_map(|(from, targets)| targets.iter().map(|to| (from.clone(), to.clone())))
            .collect(),
        files: Some(shape.files.clone()),
    });
    let listed: BTreeSet<&String> = shape.files.iter().collect();
    let cycles = rules
        .cycles
        .iter()
        .flat_map(|rule| evaluate_cycles(rule, &graph));
    let orphans = rules
        .orphans
        .iter()
        .flat_map(|rule| evaluate_orphans(rule, &graph))
        .filter(|one| listed.contains(&one.file));
    let reach = rules
        .reach
        .iter()
        .flat_map(|rule| evaluate_reach(rule, &graph));
    Judgement {
        refused_by: cycles.chain(orphans).chain(reach).collect(),
        selected_by: None,
    }
}
