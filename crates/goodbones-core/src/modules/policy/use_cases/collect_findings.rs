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
pub use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::domain::graph::{build_graph, evaluate_graph, has_graph_rules};
use crate::modules::policy::load::LoadedPolicy;
use crate::ports::FileSystem;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CollectOptions {
    /// Build the graph even when no rule needs it: the snapshot counts cycles and orders
    /// violations by it.
    pub graph: bool,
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
        let one = evaluate_file(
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

#[cfg(test)]
mod tests {
    use super::{CollectOptions, collect_findings_use_case};
    use crate::kernel::violation::ViolationKind;
    use crate::modules::policy::use_cases::fixture;
    use crate::testing::FileSystemFake;

    #[test]
    fn graph_violations_come_first_then_each_files_and_every_edge_is_kept() {
        let policy = fixture::policy();
        let files = fixture::files();
        let findings = collect_findings_use_case(
            &policy,
            &FileSystemFake::default(),
            &files,
            fixture::facts_of,
            CollectOptions::default(),
        );
        assert_eq!(findings.files, 3);
        assert_eq!(findings.violations.len(), 1);
        assert_eq!(findings.violations[0].kind, ViolationKind::Graph);
        assert_eq!(
            findings.violations[0].subject.as_deref(),
            Some("src/a.ts ↔ src/b.ts")
        );
        assert_eq!(findings.unresolved.len(), 1);
        assert_eq!(findings.unresolved[0].specifier, "./missing.js");
        assert_eq!(findings.edges.len(), 2);
        // A graph rule needs the graph, so it is kept whether or not the caller asked.
        assert_eq!(findings.graph.unwrap().files, files);
    }
}
