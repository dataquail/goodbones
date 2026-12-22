//! The verdict of a policy's rules on an import or a shape nobody wrote. Every judgement is an
//! evaluator's: what is here hands one its question.

use std::collections::BTreeSet;

use crate::kernel::errors::ImportUnresolved;
use crate::kernel::facts::Binding;
use crate::kernel::js_regex::JsRegex;
use crate::kernel::violation::Violation;
use crate::modules::expectations::domain::expectations::{GraphExpectation, Verdict};
use crate::modules::manifest::domain::lower::selects_every_file;
use crate::modules::manifest::domain::rules::GraphProbe;
use crate::modules::policy::domain::evaluate::exports::evaluate_selected_bindings;
use crate::modules::policy::domain::evaluate::imports::evaluate_resolved_edge;
use crate::modules::policy::domain::exports::{CompiledExportRule, export_rules_selecting};
use crate::modules::policy::domain::graph::{
    CompiledGraph, Graph, cycles_in, evaluate_cycles, evaluate_orphans, evaluate_reach, graph_of,
};
use crate::modules::policy::domain::imports::{CompiledImportRule, rules_selecting};
use crate::modules::policy::domain::patterns::any_matches;
use crate::ports::{ModuleResolver, ResolvedTarget};

/// What the rules said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Judgement {
    pub refused_by: Vec<Violation>,
    /// The rules that were asked: those that select the importing file, or that a shape gives
    /// something to judge.
    pub selected_by: Vec<String>,
    /// Allowed, and no rule says anything of the importing file, or of the shape, that it does not
    /// say of every file: a misspelled path is allowed so too.
    pub vacuous: bool,
}

impl Judgement {
    pub fn verdict(&self) -> Verdict {
        if self.refused_by.is_empty() {
            Verdict::Allowed
        } else {
            Verdict::Refused
        }
    }

    /// Whether the rules said what was expected, through the rule `by` names. An `allowed` that
    /// no rule had a say in is not something the policy said.
    pub fn holds(&self, expect: Verdict, by: Option<&str>) -> bool {
        self.verdict() == expect
            && !(expect == Verdict::Allowed && self.vacuous)
            && by.is_none_or(|rule| self.refused_by.iter().any(|one| one.rule_name == rule))
    }
}

/// Whether a rule names a file: it is among those the rule is about, and they are not all files,
/// or it is one of the exceptions to a rule about all of them.
fn names(from: &[JsRegex], from_not: &[JsRegex], file: &str) -> bool {
    if from.iter().any(|one| selects_every_file(one.source())) {
        any_matches(from_not, file)
    } else {
        any_matches(from, file)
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
    let mut named = imports
        .iter()
        .any(|rule| names(&rule.from, &rule.from_not, from));
    let mut asked: Vec<String> = selected.iter().map(|(rule, _)| rule.name.clone()).collect();
    let mut refused_by = evaluate_resolved_edge(&selected, from, target);
    if let Some(binding) = binding {
        let selected = export_rules_selecting(exports, from);
        named |= exports
            .iter()
            .any(|rule| names(&rule.from, &rule.from_not, from));
        asked.extend(selected.iter().map(|(rule, _)| rule.name.clone()));
        let found =
            evaluate_selected_bindings(&selected, &Stated(target), from, &target.path, &[binding])?;
        refused_by.extend(found.into_iter().map(|one| one.violation));
    }
    Ok(Judgement {
        vacuous: refused_by.is_empty() && !named,
        refused_by,
        selected_by: asked,
    })
}

/// The rules a shape gives something to judge: a cycle, a file listed, or a file that imports,
/// which a reach rule names on either side (that the other way round is legal is worth stating). A
/// file a rule makes an exception of counts, since the rule names it.
fn asked_of(rules: &CompiledGraph, shape: &GraphExpectation, graph: &Graph) -> Vec<String> {
    let in_a_cycle = cycles_in(graph).concat();
    let importing: Vec<&String> = shape
        .edges
        .iter()
        .filter(|(_, targets)| !targets.is_empty())
        .map(|(from, _)| from)
        .collect();
    let any =
        |scope: &[JsRegex], files: &[&String]| files.iter().any(|one| any_matches(scope, one));
    let in_a_cycle: Vec<&String> = in_a_cycle.iter().collect();
    let listed: Vec<&String> = shape.files.iter().collect();
    let cycles = rules
        .cycles
        .iter()
        .filter(|rule| any(&rule.within, &in_a_cycle));
    let orphans = rules
        .orphans
        .iter()
        .filter(|rule| any(&rule.within, &listed));
    let reach = rules
        .reach
        .iter()
        .filter(|rule| any(&rule.from, &importing) || any(&rule.to, &importing));
    cycles
        .map(|rule| &rule.name)
        .chain(orphans.map(|rule| &rule.name))
        .chain(reach.map(|rule| &rule.name))
        .cloned()
        .collect()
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
    let refused_by: Vec<Violation> = cycles.chain(orphans).chain(reach).collect();
    let selected_by = asked_of(rules, shape, &graph);
    Judgement {
        vacuous: refused_by.is_empty() && selected_by.is_empty(),
        refused_by,
        selected_by,
    }
}
