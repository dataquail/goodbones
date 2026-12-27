//! The whole-tree loop of `check` (`collectFindings` in `packages/cli/src/findings.ts`): the
//! import graph when a graph rule or the caller needs it, the graph family's violations, then the
//! per-file families over every walked file, in that order.
//!
//! The host walks the tree and owns the parse cache: `facts_of` is asked for a file's facts as
//! often as the graph pass and the per-file pass need them, and a host answers from its cache.
//! Campaigns are evaluated beside this loop by the family that owns them (#172).

use std::borrow::Borrow;

use crate::kernel::facts::SourceFacts;
use crate::modules::policy::domain::evaluate::file::{
    PerFileRules, UnresolvedPolicy, evaluate_file,
};
use crate::modules::policy::domain::evaluate::structure::Texts;
use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::domain::graph::{
    CompiledGraph, build_graph, evaluate_graph, has_graph_rules,
};
use crate::ports::{FileSystem, ModuleResolver};

/// What the loop reads of a loaded policy.
#[derive(Clone, Copy)]
pub struct TreeRules<'a> {
    pub graph: &'a CompiledGraph,
    pub per_file: PerFileRules<'a>,
    pub unresolved: UnresolvedPolicy<'a>,
    pub resolver: &'a dyn ModuleResolver,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CollectOptions {
    /// Build the graph even when no rule needs it: the snapshot counts cycles and orders
    /// violations by it.
    pub graph: bool,
}

/// Evaluates every file of `files` (walked, sorted, and of a loaded language's extensions).
pub fn collect_findings<F, S>(
    rules: TreeRules<'_>,
    file_system: &dyn FileSystem,
    files: &[String],
    texts: &Texts<'_>,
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

    let needs_graph = has_graph_rules(rules.graph);
    if options.graph || needs_graph {
        let graph = build_graph(files, rules.resolver, &mut facts_of);
        if needs_graph {
            findings
                .violations
                .extend(evaluate_graph(rules.graph, &graph));
        }
        findings.graph = Some(graph);
    }

    for file in files {
        let one = evaluate_file(
            rules.per_file,
            rules.unresolved,
            file_system,
            rules.resolver,
            file,
            texts,
            || facts_of(file),
        );
        findings.violations.extend(one.violations);
        findings.repeated.extend(one.repeated);
        findings.unresolved.extend(one.unresolved);
        findings.edges.extend(one.edges);
    }
    findings
}
