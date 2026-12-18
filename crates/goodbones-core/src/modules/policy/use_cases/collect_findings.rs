//! The whole-tree loop of `check` (`collectFindings` in `packages/cli/src/findings.ts`): the
//! import graph when a graph rule or the caller needs it, the graph family's violations, then the
//! per-file families over every walked file, in that order.
//!
//! The host walks the tree and owns the parse cache: `facts_of` is asked for a file's facts as
//! often as the graph pass and the per-file pass need them, and a host answers from its cache.
//! Campaigns are evaluated beside this loop by the family that owns them (#172).

use std::borrow::Borrow;

use crate::kernel::facts::SourceFacts;
use crate::kernel::violation::Violation;
use crate::modules::policy::domain::edges::{ObservedEdge, UnresolvedEdge};
use crate::modules::policy::domain::graph::{Graph, build_graph, evaluate_graph, has_graph_rules};
use crate::modules::policy::load::LoadedPolicy;
use crate::modules::policy::use_cases::evaluate_file::{
    PerFileRules, UnresolvedPolicy, evaluate_file_use_case,
};
use crate::ports::FileSystem;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CollectOptions {
    /// Build the graph even when no rule needs it: the snapshot counts cycles and orders
    /// violations by it.
    pub graph: bool,
}

/// What the tree makes of the policy.
#[derive(Debug, Clone, Default)]
pub struct Findings {
    /// The graph family's, then each file's, in walk order.
    pub violations: Vec<Violation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// How many files were evaluated.
    pub files: usize,
    /// Every edge resolved from a file under an import rule: what the slack report reads.
    pub edges: Vec<ObservedEdge>,
    /// The import graph, when a graph rule needed it or the caller asked.
    pub graph: Option<Graph>,
}

/// Evaluates every file of `files` (walked, sorted, and of a loaded language's extensions).
pub fn collect_findings_use_case<F, S>(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    files: &[String],
    mut facts_of: F,
    options: CollectOptions,
) -> Findings
where
    F: FnMut(&str) -> S,
    S: Borrow<SourceFacts>,
{
    let mut findings = Findings {
        files: files.len(),
        ..Findings::default()
    };

    let needs_graph = has_graph_rules(&policy.graph);
    if options.graph || needs_graph {
        let graph = build_graph(files, &policy.resolver, &mut facts_of);
        if needs_graph {
            findings
                .violations
                .extend(evaluate_graph(&policy.graph, &graph));
        }
        findings.graph = Some(graph);
    }

    let rules = PerFileRules::of(policy);
    let unresolved = UnresolvedPolicy::of(policy);
    for file in files {
        let one = evaluate_file_use_case(
            rules,
            unresolved,
            file_system,
            &policy.resolver,
            file,
            || facts_of(file),
        );
        findings.violations.extend(one.violations);
        findings.unresolved.extend(one.unresolved);
        findings.edges.extend(one.edges);
    }
    findings
}
