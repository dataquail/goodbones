//! `check`'s report (`reportOf` in `packages/cli/src/report.ts`): every finding with its
//! fingerprint and what carries it, the coverage held to the manifest's floors and `unreached`
//! ceilings, the conformance measures held to its `limits.conformance`, and whether all of it is
//! `ok`. One value, which the text renderer and `--json` both read.

use indexmap::IndexMap;
use serde_json::Value;

use crate::kernel::js_regex::JsRegex;
use crate::modules::manifest::domain::glob::{GlobOptions, glob_to_regex_source, prefixed};
use crate::modules::manifest::domain::lower::expand_aliases;
use crate::modules::manifest::domain::manifest::{ConformanceCeilings, PerFamily};
use crate::modules::policy::domain::bound::Bound;
use crate::modules::policy::domain::coverage::{
    COVERAGE_FAMILIES, Coverage, CoverageFamily, CoverageInputs, counted_files, coverage_of,
    fraction_of, residue_of, vacancy_of,
};
use crate::modules::policy::domain::report::{
    CHECK_REPORT_VERSION, CheckReport, ConformanceReport, CoverageReport, FamilyCoverageReport,
    ManifestIdentity, MeasureCount, ReportedViolation, Residue, SnapshotCampaign,
    SnapshotConcentration, SnapshotSlack, SnapshotVacancy,
};
use crate::modules::policy::domain::slack::{is_concentrated, slack_of};
use crate::modules::policy::load::LoadedPolicy;
use crate::modules::policy::use_cases::collect_findings::Findings;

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

/// What the report is about: the walk, and the manifest it was taken against.
#[derive(Debug, Clone, Copy)]
pub struct ReportInput<'i> {
    /// The roots the host walked, as the user named them.
    pub roots: &'i [String],
    /// Every walked file of a loaded language, sorted: what coverage and the measures count.
    pub files: &'i [String],
    pub manifest: &'i ManifestIdentity,
    pub campaigns: &'i CampaignsInput,
}

/// The four conformance measures, as `conformance` names them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Measures {
    pub residue: Residue,
    pub vacant: Vec<SnapshotVacancy>,
    pub slack: Vec<SnapshotSlack>,
    pub concentration: Vec<SnapshotConcentration>,
}

/// The conformance measures, in the order every report lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConformanceMeasure {
    Residue,
    Vacant,
    Slack,
    Concentration,
}

pub const CONFORMANCE_MEASURES: [ConformanceMeasure; 4] = [
    ConformanceMeasure::Residue,
    ConformanceMeasure::Vacant,
    ConformanceMeasure::Slack,
    ConformanceMeasure::Concentration,
];

/// A family under the floor the policy states for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Shortfall {
    pub family: CoverageFamily,
    pub actual: f64,
    pub floor: f64,
}

/// A family leaving more files unreached than the ceiling the policy states for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Overrun {
    pub family: CoverageFamily,
    pub unreached: usize,
    pub ceiling: f64,
}

/// A conformance measure over the ceiling the policy states for it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Excess {
    pub measure: ConformanceMeasure,
    pub count: usize,
    pub ceiling: f64,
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

/// A `limits.outside` glob that does not compile: the sentence the TypeScript engine throws.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{detail}")]
pub struct LimitsInvalid {
    pub detail: String,
}

/// `outsideOf`: the patterns `limits.outside` names, alias-expanded, each a subtree.
pub fn outside_of(policy: &LoadedPolicy<'_>) -> Result<Vec<JsRegex>, LimitsInvalid> {
    let globs = policy
        .config
        .limits
        .as_ref()
        .and_then(|limits| limits.outside.as_ref())
        .map(crate::modules::manifest::domain::manifest::Globs::list)
        .unwrap_or_default();
    let aliases = policy.config.aliases.clone().unwrap_or_default();
    globs
        .iter()
        .map(|glob| {
            let compiled = glob_to_regex_source(
                &expand_aliases(glob, &aliases),
                &IndexMap::new(),
                GlobOptions::referring(1),
            )
            .map_err(|detail| LimitsInvalid { detail })?;
            JsRegex::new(&prefixed(&compiled.source)).map_err(|error| LimitsInvalid {
                detail: error.to_string(),
            })
        })
        .collect()
}

fn floor_of(floors: Option<&PerFamily>, family: CoverageFamily) -> Option<f64> {
    let floors = floors?;
    match family {
        CoverageFamily::Imports => floors.imports,
        CoverageFamily::Structure => floors.structure,
        CoverageFamily::Members => floors.members,
        CoverageFamily::Surface => floors.surface,
        CoverageFamily::Graph => floors.graph,
    }
}

fn ceiling_of(ceilings: Option<&ConformanceCeilings>, measure: ConformanceMeasure) -> Option<f64> {
    let ceilings = ceilings?;
    match measure {
        ConformanceMeasure::Residue => ceilings.residue,
        ConformanceMeasure::Vacant => ceilings.vacant,
        ConformanceMeasure::Slack => ceilings.slack,
        ConformanceMeasure::Concentration => ceilings.concentration,
    }
}

/// The coverage rows: per family, the files it reaches of those counted, with the floor
/// `limits.coverage` and the ceiling `limits.unreached` state for it.
pub fn coverage_report_of(policy: &LoadedPolicy<'_>, found: &Coverage) -> CoverageReport {
    let limits = policy.config.limits.as_ref();
    let floors = limits.and_then(|one| one.coverage.as_ref());
    let unreached = limits.and_then(|one| one.unreached.as_ref());
    let row = |family| FamilyCoverageReport {
        covered: found.covered(family),
        total: found.files,
        floor: floor_of(floors, family),
        ceiling: floor_of(unreached, family),
    };
    CoverageReport {
        imports: row(CoverageFamily::Imports),
        structure: row(CoverageFamily::Structure),
        members: row(CoverageFamily::Members),
        surface: row(CoverageFamily::Surface),
        graph: row(CoverageFamily::Graph),
    }
}

impl CoverageReport {
    pub fn row(&self, family: CoverageFamily) -> &FamilyCoverageReport {
        match family {
            CoverageFamily::Imports => &self.imports,
            CoverageFamily::Structure => &self.structure,
            CoverageFamily::Members => &self.members,
            CoverageFamily::Surface => &self.surface,
            CoverageFamily::Graph => &self.graph,
        }
    }
}

impl ConformanceReport {
    pub fn row(&self, measure: ConformanceMeasure) -> &MeasureCount {
        match measure {
            ConformanceMeasure::Residue => &self.residue,
            ConformanceMeasure::Vacant => &self.vacant,
            ConformanceMeasure::Slack => &self.slack,
            ConformanceMeasure::Concentration => &self.concentration,
        }
    }
}

/// `shortfallsOf`: the families under their floor.
pub fn shortfalls_of(coverage: &CoverageReport) -> Vec<Shortfall> {
    COVERAGE_FAMILIES
        .iter()
        .filter_map(|family| {
            let row = coverage.row(*family);
            let floor = row.floor?;
            let actual = fraction_of(row.covered, row.total);
            Bound::floor(floor).breaches(actual).then_some(Shortfall {
                family: *family,
                actual,
                floor,
            })
        })
        .collect()
}

/// `overrunsOf`: the families leaving more files unreached than their ceiling.
pub fn overruns_of(coverage: &CoverageReport) -> Vec<Overrun> {
    COVERAGE_FAMILIES
        .iter()
        .filter_map(|family| {
            let row = coverage.row(*family);
            let ceiling = row.ceiling?;
            let unreached = row.total.saturating_sub(row.covered);
            #[allow(clippy::cast_precision_loss)]
            let breached = Bound::ceiling(ceiling).breaches(unreached as f64);
            breached.then_some(Overrun {
                family: *family,
                unreached,
                ceiling,
            })
        })
        .collect()
}

/// `excessesOf`: the measures over their ceiling.
pub fn excesses_of(conformance: &ConformanceReport) -> Vec<Excess> {
    CONFORMANCE_MEASURES
        .iter()
        .filter_map(|measure| {
            let row = conformance.row(*measure);
            let ceiling = row.ceiling?;
            #[allow(clippy::cast_precision_loss)]
            let breached = Bound::ceiling(ceiling).breaches(row.count as f64);
            breached.then_some(Excess {
                measure: *measure,
                count: row.count,
                ceiling,
            })
        })
        .collect()
}

fn coverage_inputs<'p>(policy: &'p LoadedPolicy<'_>) -> CoverageInputs<'p> {
    CoverageInputs {
        imports: &policy.import_rules,
        structure: &policy.structure,
        members: &policy.member_rules,
        surface: &policy.surface_rules,
        graph: &policy.graph,
    }
}

/// What `architecture coverage` prints: the walk, the files the limits count, and per family how
/// many of those it reaches, with the floors and ceilings.
#[derive(Debug, Clone, PartialEq)]
pub struct CoverageMeasure {
    pub walked: usize,
    pub outside: usize,
    pub coverage: Coverage,
    pub report: CoverageReport,
}

pub fn measure_coverage_use_case(
    policy: &LoadedPolicy<'_>,
    files: &[String],
) -> Result<CoverageMeasure, LimitsInvalid> {
    let counted = counted_files(files, &outside_of(policy)?);
    let coverage = coverage_of(coverage_inputs(policy), &counted);
    Ok(CoverageMeasure {
        walked: files.len(),
        outside: files.len() - counted.len(),
        report: coverage_report_of(policy, &coverage),
        coverage,
    })
}

/// `reportOf`.
pub fn check_report_use_case(
    policy: &LoadedPolicy<'_>,
    findings: &Findings,
    input: ReportInput<'_>,
) -> Result<CheckOutcome, LimitsInvalid> {
    let baseline = policy.baseline.filter();
    let stale = policy.baseline.stale_entries_of(&findings.violations);

    let mut violations: Vec<ReportedViolation> = findings
        .violations
        .iter()
        .map(|violation| ReportedViolation::of(violation, baseline.is_baselined(violation)))
        .collect();
    violations.extend(input.campaigns.hits.iter().cloned());

    let outside = outside_of(policy)?;
    let counted = counted_files(input.files, &outside);
    let inputs = coverage_inputs(policy);
    let found = coverage_of(inputs, &counted);
    let coverage = coverage_report_of(policy, &found);
    let shortfalls = shortfalls_of(&coverage);
    let overruns = overruns_of(&coverage);

    // Residue counts the files the limits count; a node is live or vacant by every file under
    // it, counted or not, and slack is measured over every walked file.
    let slack = slack_of(&policy.import_rules, &findings.edges, input.files);
    let measures = Measures {
        residue: residue_of(inputs, &counted),
        vacant: vacancy_of(&policy.import_rules, input.files),
        slack: slack.slack,
        concentration: slack.concentration,
    };

    let ceilings = policy
        .config
        .limits
        .as_ref()
        .and_then(|limits| limits.conformance.as_ref());
    let measure = |measure, count| MeasureCount {
        count,
        ceiling: ceiling_of(ceilings, measure),
    };
    let conformance = ConformanceReport {
        residue: measure(ConformanceMeasure::Residue, measures.residue.files.len()),
        vacant: measure(ConformanceMeasure::Vacant, measures.vacant.len()),
        slack: measure(ConformanceMeasure::Slack, measures.slack.len()),
        concentration: measure(
            ConformanceMeasure::Concentration,
            measures
                .concentration
                .iter()
                .filter(|one| is_concentrated(one))
                .count(),
        ),
    };
    let excesses = excesses_of(&conformance);

    let reportable = violations
        .iter()
        .filter(|one| !one.baselined && !one.ledgered)
        .count();
    let ok = reportable == 0
        && findings.unresolved.is_empty()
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
