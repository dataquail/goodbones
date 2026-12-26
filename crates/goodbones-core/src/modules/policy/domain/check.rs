//! `check`'s report and the conformance snapshot, assembled (`reportOf` and `snapshotOf` in
//! `packages/cli/src/report.ts`): every finding with its fingerprint and what carries it, the
//! coverage held to its floors and ceilings, the conformance measures held to theirs, whether all
//! of it is `ok`, and, for the snapshot, the violations ordered leaves first.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde_json::Value;

use crate::kernel::ordering::Collation;
use crate::modules::baseline::domain::baseline::Baseline;
use crate::modules::manifest::domain::manifest::Manifest;
use crate::modules::manifest::domain::rules::Adoption;
use crate::modules::policy::domain::conformance::{
    Excess, Measures, conformance_report_of, excesses_of, measures_of,
};
use crate::modules::policy::domain::coverage::{CoverageInputs, counted_files, coverage_of};
use crate::modules::policy::domain::findings::Findings;
use crate::modules::policy::domain::graph::{Graph, cycles_in, height_of};
use crate::modules::policy::domain::limits::{
    LimitsInvalid, Overrun, Shortfall, coverage_report_of, outside_of, overruns_of, shortfalls_of,
};
use crate::modules::policy::domain::report::{
    CHECK_REPORT_VERSION, CheckReport, ManifestIdentity, ReportedViolation, SNAPSHOT_VERSION,
    Snapshot, SnapshotBaseline, SnapshotCampaign,
};

/// What the `campaigns` family contributes to a report, empty when no campaign runs. The core
/// never looks inside it: the family that owns campaigns (#172) fills it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CampaignsInput {
    /// The hits that count: those whose objective is in window for the sector they fall in.
    pub hits: Vec<ReportedViolation>,
    /// `check --json`'s `campaigns`.
    pub reports: Vec<Value>,
    /// How many campaign failures make `check` fail.
    pub failures: usize,
    /// `conformance --json`'s `campaigns`.
    pub snapshot: Vec<SnapshotCampaign>,
}

/// What a report is about: the walk, and the manifest it was taken against.
#[derive(Debug, Clone, Copy)]
pub struct ReportInput<'i> {
    /// The roots the host walked, as the user named them.
    pub roots: &'i [String],
    /// Every walked file of a loaded language, sorted: what coverage and the measures count.
    pub files: &'i [String],
    pub manifest: &'i ManifestIdentity,
    pub campaigns: &'i CampaignsInput,
}

/// The parts of a policy a report reads.
#[derive(Debug, Clone, Copy)]
pub struct ReportPolicy<'p> {
    pub rules: CoverageInputs<'p>,
    pub config: &'p Manifest,
    pub adoption: &'p Adoption,
}

/// The report, the measures the snapshot lists, and why the report is not `ok`.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckOutcome {
    pub report: CheckReport,
    pub measures: Measures,
    pub shortfalls: Vec<Shortfall>,
    pub overruns: Vec<Overrun>,
    pub excesses: Vec<Excess>,
}

/// `reportOf`, over the baseline the host read at report time.
pub fn check_outcome_of(
    policy: ReportPolicy<'_>,
    baseline: &Baseline,
    findings: &Findings,
    input: ReportInput<'_>,
) -> Result<CheckOutcome, LimitsInvalid> {
    let filter = baseline.filter();
    // An entry about a file nobody could read fires no more, and is not fixed. A graph entry can
    // name another file than the one that cut the cycle, so none is called stale.
    let stale = if findings.unparsed.is_empty() && findings.unread.is_empty() {
        baseline.stale_entries_of(&findings.violations)
    } else {
        Vec::new()
    };

    let mut violations: Vec<ReportedViolation> = findings
        .violations
        .iter()
        .map(|violation| ReportedViolation::of(violation, filter.is_baselined(violation)))
        .collect();
    violations.extend(input.campaigns.hits.iter().cloned());

    let limits = policy.config.limits.as_ref();
    let counted = counted_files(input.files, &outside_of(policy.config)?);
    let coverage = coverage_report_of(limits, &coverage_of(policy.rules, &counted));
    let shortfalls = shortfalls_of(&coverage);
    let overruns = overruns_of(&coverage);

    let measures = measures_of(policy.rules, &findings.edges, input.files, &counted);
    let conformance = conformance_report_of(limits, &measures);
    let excesses = excesses_of(&conformance);

    let reportable = violations
        .iter()
        .filter(|one| !one.baselined && !one.ledgered)
        .count();
    let ok = reportable == 0
        && findings.unresolved.is_empty()
        && findings.unparsed.is_empty()
        && findings.unread.is_empty()
        && stale.is_empty()
        && shortfalls.is_empty()
        && overruns.is_empty()
        && excesses.is_empty()
        && input.campaigns.failures == 0;

    Ok(CheckOutcome {
        report: CheckReport {
            version: CHECK_REPORT_VERSION,
            files: findings.files,
            outside: input.files.len() - counted.len(),
            roots: input.roots.to_vec(),
            ok,
            manifest: input.manifest.clone(),
            violations,
            unresolved: findings.unresolved.clone(),
            unparsed: findings.unparsed.clone(),
            unread: findings.unread.clone(),
            stale,
            coverage,
            conformance,
            adoption: policy.adoption.clone(),
            campaigns: input.campaigns.reports.clone(),
        },
        measures,
        shortfalls,
        overruns,
        excesses,
    })
}

/// `snapshotOf`: the check outcome grown with the residue, slack, cycle count and the size of
/// the debt. Violations are ordered by the height of what they name in the import graph, leaves
/// first, and ties by `collation` (the oracle's `localeCompare`). Without a graph, the walk
/// stands for one with no edges, as the oracle's does.
pub fn snapshot_of(
    outcome: CheckOutcome,
    graph: Option<&Graph>,
    files: &[String],
    baseline: &Baseline,
    campaigns: &CampaignsInput,
    collation: &Collation,
) -> Snapshot {
    let edgeless;
    let graph = if let Some(graph) = graph {
        graph
    } else {
        edgeless = Graph {
            files: files.to_vec(),
            edges: BTreeMap::default(),
        };
        &edgeless
    };
    let heights = height_of(graph);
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
        Ordering::Equal => collation.compare(&left.fingerprint, &right.fingerprint),
        other @ (Ordering::Less | Ordering::Greater) => other,
    });

    Snapshot {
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
        unparsed: report.unparsed,
        unread: report.unread,
        stale: report.stale,
        baseline: SnapshotBaseline {
            size: baseline.entries.len(),
        },
        cycles: cycles_in(graph).len(),
        slack: outcome.measures.slack,
        concentration: outcome.measures.concentration,
        adoption: report.adoption,
        campaigns: campaigns.snapshot.clone(),
    }
}
