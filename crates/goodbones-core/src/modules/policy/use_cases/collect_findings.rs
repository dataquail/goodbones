//! The whole tree under a loaded policy, for a host that holds the facts (`domain::collect`).

use std::borrow::Borrow;

use crate::kernel::facts::SourceFacts;
pub use crate::modules::policy::domain::collect::CollectOptions;
use crate::modules::policy::domain::collect::{TreeRules, collect_findings};
use crate::modules::policy::domain::evaluate::file::{PerFileRules, UnresolvedPolicy};
use crate::modules::policy::domain::evaluate::structure::Texts;
pub use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::load::LoadedPolicy;
use crate::ports::FileSystem;

impl<'a> TreeRules<'a> {
    /// The rules of a loaded policy.
    pub fn of(policy: &'a LoadedPolicy<'_>) -> Self {
        Self {
            graph: &policy.graph,
            per_file: PerFileRules::of(policy),
            unresolved: UnresolvedPolicy::of(policy),
            resolver: &policy.resolver,
        }
    }
}

/// Evaluates every file of `files` (walked, sorted, and of a loaded language's extensions).
pub fn collect_findings_use_case<F, S>(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    files: &[String],
    texts: &Texts<'_>,
    facts_of: F,
    options: CollectOptions,
) -> Findings
where
    F: FnMut(&str) -> S,
    S: Borrow<SourceFacts>,
{
    let rules = TreeRules::of(policy);
    collect_findings(rules, file_system, files, texts, facts_of, options)
}

#[cfg(test)]
mod tests {
    use super::{CollectOptions, collect_findings_use_case};
    use crate::kernel::violation::ViolationKind;
    use crate::modules::policy::domain::evaluate::structure::{Read, Texts};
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
            &Texts::new(&|_| std::rc::Rc::default(), &|_| Read::default()),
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
