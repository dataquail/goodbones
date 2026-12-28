//! The verdict of a policy's rules on an import or a shape nobody wrote. Every judgement is an
//! evaluator's: what is here hands one its question.

use std::collections::BTreeSet;

use crate::kernel::errors::ImportUnresolved;
use crate::kernel::facts::{Binding, Pulled};
use crate::kernel::js_regex::JsRegex;
use crate::kernel::violation::Violation;
use crate::modules::expectations::domain::expectations::{GraphExpectation, Verdict};
use crate::modules::manifest::domain::lower::selects_every_file;
use crate::modules::manifest::domain::rules::GraphProbe;
use crate::modules::policy::domain::evaluate::exports::evaluate_selected_bindings;
use crate::modules::policy::domain::evaluate::imports::evaluate_resolved_edge;
use crate::modules::policy::domain::exports::{CompiledExportRule, export_rules_selecting};
use crate::modules::policy::domain::graph::{
    CompiledGraph, evaluate_cycles, evaluate_orphans, evaluate_reach, graph_of, targets_among,
};
use crate::modules::policy::domain::imports::{CompiledImportRule, reports, rules_selecting};
use crate::modules::policy::domain::patterns::{Pattern, any_matches, is_excepted, matches_any};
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

/// Whether an import rule has something to say of the file and this target: the file is among those
/// the rule is about, and they are not all files, or it is an exception to a rule about all of them
/// that would refuse the target.
fn has_a_say(rule: &CompiledImportRule, file: &str, target: &ResolvedTarget) -> bool {
    match rule.from.iter().find_map(|one| one.exec(file)) {
        Some(captures) if rule.from.iter().any(|one| selects_every_file(one.source())) => {
            matches_any(&rule.from_not, &captures, file) && reports(rule, &captures, target)
        }
        found => found.is_some(),
    }
}

/// Whether an export rule names a file: it is among those the rule is about, and they are not all
/// files, or it is one of the exceptions to a rule about all of them.
fn names(from: &[JsRegex], from_not: &[Pattern], file: &str) -> bool {
    if from.iter().any(|one| selects_every_file(one.source())) {
        is_excepted(from, from_not, file)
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

/// The first rule over the names an import pulls that selects `from` and is about `target`: it says
/// nothing of an import that states no name.
pub fn judges_the_names<'r>(
    imports: &'r [CompiledImportRule],
    from: &str,
    target: &ResolvedTarget,
) -> Option<&'r CompiledImportRule> {
    let selected = rules_selecting(imports, from).into_iter();
    let mut asking = selected
        .filter(|(rule, captures)| rule.symbols.is_some() && reports(rule, captures, target));
    asking.next().map(|(rule, _)| rule)
}

/// An import of `target` from `from`, which takes `binding` when one is stated. A file under one of
/// the `unrestricted` paths is one the policy speaks of, though no rule comes of it.
pub fn judge_import(
    imports: &[CompiledImportRule],
    exports: &[CompiledExportRule],
    unrestricted: &[JsRegex],
    from: &str,
    target: &ResolvedTarget,
    binding: Option<Binding>,
    reads_paths: bool,
) -> Result<Judgement, ImportUnresolved> {
    let selected = rules_selecting(imports, from);
    let mut named =
        names(unrestricted, &[], from) || imports.iter().any(|rule| has_a_say(rule, from, target));
    let mut asked: Vec<String> = selected.iter().map(|(rule, _)| rule.name.clone()).collect();
    let pulled = Pulled {
        bindings: binding.as_slice(),
        times: 1,
        bare: 0,
        reads_paths,
    };
    let mut refused_by = evaluate_resolved_edge(&selected, from, target, pulled);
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

/// The rules a shape gives something to judge: a file listed, for an orphans rule, and for the
/// others a file that imports. A reach rule names one on either side, since that the other way
/// round is legal is worth stating. A file a rule makes an exception of counts, since the rule
/// names it.
fn asked_of(rules: &CompiledGraph, shape: &GraphExpectation) -> Vec<String> {
    let importing: Vec<&String> = shape
        .edges
        .iter()
        .filter(|(_, targets)| !targets.is_empty())
        .map(|(from, _)| from)
        .collect();
    let any =
        |scope: &[JsRegex], files: &[&String]| files.iter().any(|one| any_matches(scope, one));
    let listed: Vec<&String> = shape.files.iter().collect();
    let cycles = rules
        .cycles
        .iter()
        .filter(|rule| any(&rule.within, &importing));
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
/// are asked about, since a small graph's first file is imported by nothing. A build starts at the
/// files it starts at in the repository.
pub fn judge_graph(
    rules: &CompiledGraph,
    shape: &GraphExpectation,
    resolver: &dyn ModuleResolver,
) -> Judgement {
    let mut graph = graph_of(&GraphProbe {
        edges: shape
            .edges
            .iter()
            .flat_map(|(from, targets)| targets.iter().map(|to| (from.clone(), to.clone())))
            .collect(),
        files: Some(shape.files.clone()),
    });
    graph.build_targets = targets_among(&graph.files, resolver);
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
    let selected_by = asked_of(rules, shape);
    Judgement {
        vacuous: refused_by.is_empty() && selected_by.is_empty(),
        refused_by,
        selected_by,
    }
}
