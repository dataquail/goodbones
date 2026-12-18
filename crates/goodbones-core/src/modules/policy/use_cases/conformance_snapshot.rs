//! The conformance snapshot (`snapshotOf` in `packages/cli/src/report.ts`): `check`'s report grown
//! with what no family reaches, what the allowlists permit and nothing uses, the cycle count and
//! the size of the debt, with the violations ordered leaves first.

use std::cmp::Ordering;

use crate::kernel::ordering::locale_compare;
use crate::modules::policy::domain::graph::{Graph, cycles_in, height_of};
use crate::modules::policy::domain::report::{
    ReportedViolation, SNAPSHOT_VERSION, Snapshot, SnapshotBaseline,
};
use crate::modules::policy::load::LoadedPolicy;
use crate::modules::policy::use_cases::check_report::{
    LimitsInvalid, ReportInput, check_report_use_case,
};
use crate::modules::policy::use_cases::collect_findings::Findings;

/// `findings` should have been collected with `CollectOptions { graph: true }`; without a graph
/// the walk stands for one with no edges, as the oracle does.
pub fn conformance_snapshot_use_case(
    policy: &LoadedPolicy<'_>,
    findings: &Findings,
    input: ReportInput<'_>,
) -> Result<Snapshot, LimitsInvalid> {
    let outcome = check_report_use_case(policy, findings, input)?;
    let edgeless;
    let graph = match &findings.graph {
        Some(graph) => graph,
        None => {
            edgeless = Graph {
                files: input.files.to_vec(),
                edges: Default::default(),
            };
            &edgeless
        }
    };
    let heights = height_of(graph);

    // Leaf edges first: the cost of fixing a violation is roughly how much of the graph stands
    // beneath its target. Ties keep `localeCompare`'s order of fingerprints.
    let height = |one: &ReportedViolation| -> usize {
        heights
            .get(one.subject.as_deref().unwrap_or(""))
            .or_else(|| heights.get(&one.file))
            .copied()
            .unwrap_or(0)
    };
    let report = outcome.report;
    let mut violations = report.violations;
    violations.sort_by(|left, right| match height(left).cmp(&height(right)) {
        Ordering::Equal => locale_compare(&left.fingerprint, &right.fingerprint),
        other => other,
    });

    Ok(Snapshot {
        version: SNAPSHOT_VERSION,
        manifest: report.manifest,
        roots: report.roots,
        files: report.files,
        outside: report.outside,
        ok: report.ok,
        coverage: report.coverage,
        conformance: report.conformance,
        residue: outcome.measures.residue,
        vacant: outcome.measures.vacant,
        violations,
        unresolved: report.unresolved,
        stale: report.stale,
        baseline: SnapshotBaseline {
            size: policy.baseline.entries.len(),
        },
        cycles: cycles_in(graph).len(),
        slack: outcome.measures.slack,
        concentration: outcome.measures.concentration,
        adoption: report.adoption,
        campaigns: input.campaigns.snapshot.clone(),
    })
}
