//! The documents `check --json` and `conformance --json` print, as wire types: `CheckReport`
//! (`packages/cli/src/report.ts`) and the conformance `Snapshot` (`packages/core/src/domain/
//! snapshot.ts`, whose schema is `snapshot_schema.rs`, published as `schema/conformance.schema.json`).
//!
//! Fields are in the order the TypeScript engine writes them, an absent optional key is omitted,
//! and a number the oracle holds as a JavaScript number (a floor, a ceiling, a progress) is
//! written as JavaScript writes it: `5`, not `5.0`. So a document either engine wrote compares
//! with the other's as JSON values.
//!
//! The campaign fields are declared here because the TypeScript core declares them: a published
//! report format is a shared contract even though the `campaigns` family fills it.

use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::kernel::violation::{Violation, ViolationKind};
use crate::modules::manifest::domain::rules::{Adoption, AllowanceKind};
use crate::modules::policy::domain::coverage_family::CoverageFamily;
use crate::modules::policy::domain::edges::UnresolvedEdge;
use crate::modules::policy::domain::unread::UnreadFolder;

/// `SNAPSHOT_VERSION`.
pub const SNAPSHOT_VERSION: u32 = 2;

/// `CheckReport.version`.
pub const CHECK_REPORT_VERSION: u32 = 1;

/// Writes an `f64` as `JSON.stringify` would: an integral value without a fraction.
pub fn js_number<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
    const SAFE: f64 = 9_007_199_254_740_991.0;
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= SAFE {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "checked finite, whole and within 2^53 just above, so the cast is exact"
        )]
        let integral = *value as i64;
        serializer.serialize_i64(integral)
    } else {
        serializer.serialize_f64(*value)
    }
}

pub fn js_number_opt<S: Serializer>(value: &Option<f64>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(one) => js_number(one, serializer),
        None => serializer.serialize_none(),
    }
}

/// The policy a report was taken against: the root manifest file, repo-relative, and a hash of
/// its bytes, so two reports can say whether the policy changed between them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManifestIdentity {
    pub path: String,
    pub sha256: String,
}

/// The identity of the manifest at `path` (repo-relative, forward slashes) whose bytes the host
/// read. A host that could not read them passes `None`, and the hash is `""`, as the TypeScript
/// engine writes it.
pub fn manifest_identity(path: &str, bytes: Option<&[u8]>) -> ManifestIdentity {
    let sha256 = bytes.map_or_else(String::new, |bytes| {
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    });
    ManifestIdentity {
        path: path.to_owned(),
        sha256,
    }
}

/// A finding as `check` reports it: the violation, its fingerprint, and what carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportedViolation {
    pub kind: ViolationKind,
    pub rule_name: String,
    pub message: String,
    pub file: String,
    pub subject: Option<String>,
    pub fingerprint: String,
    pub baselined: bool,
    /// For a campaign hit: carried by the objective's ledger.
    pub ledgered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub objective: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sector: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
}

impl ReportedViolation {
    /// A violation the baseline does or does not carry. Never ledgered: only a campaign hit is.
    pub fn of(violation: &Violation, baselined: bool) -> Self {
        Self {
            kind: violation.kind,
            rule_name: violation.rule_name.clone(),
            message: violation.message.clone(),
            file: violation.file.clone(),
            subject: violation.subject.clone(),
            fingerprint: violation.fingerprint(),
            baselined,
            ledgered: false,
            objective: None,
            sector: None,
            entry: None,
        }
    }
}

/// One family's coverage: the files it reaches of those the limits count, and the floor and
/// ceiling the manifest states for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FamilyCoverageReport {
    pub covered: usize,
    pub total: usize,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_number_opt"
    )]
    pub floor: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_number_opt"
    )]
    pub ceiling: Option<f64>,
}

/// Per family, in the order `COVERAGE_FAMILIES` lists them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageReport {
    pub imports: FamilyCoverageReport,
    pub structure: FamilyCoverageReport,
    pub members: FamilyCoverageReport,
    pub surface: FamilyCoverageReport,
    pub graph: FamilyCoverageReport,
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

/// One conformance measure: the count, and the ceiling `limits.conformance` states for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MeasureCount {
    pub count: usize,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "js_number_opt"
    )]
    pub ceiling: Option<f64>,
}

/// Per measure, in the order `CONFORMANCE_MEASURES` lists them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConformanceReport {
    pub residue: MeasureCount,
    pub vacant: MeasureCount,
    pub slack: MeasureCount,
    pub concentration: MeasureCount,
}

/// What `check --json` prints. `campaigns` is the `campaigns` family's to fill, and opaque here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CheckReport {
    pub version: u32,
    pub files: usize,
    pub outside: usize,
    pub roots: Vec<String>,
    pub ok: bool,
    pub manifest: ManifestIdentity,
    pub violations: Vec<ReportedViolation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// The files a pack was to read and could not parse. `stale` names nothing while there is one.
    pub unparsed: Vec<String>,
    /// The files a node states a rule over and no pack reads. `stale` names nothing then either.
    pub unread: Vec<UnreadFolder>,
    pub stale: Vec<String>,
    pub coverage: CoverageReport,
    pub conformance: ConformanceReport,
    pub adoption: Adoption,
    pub campaigns: Vec<serde_json::Value>,
}

/// What no family reaches: the files, sorted, and the topmost folders wholly made of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Residue {
    pub files: Vec<String>,
    pub folders: Vec<String>,
}

/// A node that states an import allowlist, an entry of `requires`, `members`, `surface` or `lines`, or a
/// rule of `graph`, that selects no walked file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotVacancy {
    pub node: String,
    /// Distinct entries the node wrote, `allow` and `external` together.
    pub allowances: usize,
    /// The place of the entry of `requires`, where that is what selects no file: two may share a name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<String>,
    /// The place of the entry of `members`, where the `files` of that select none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<String>,
    /// The place of the entry of `surface`, where the `files` of that select none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    /// The place of the entry of `lines`, where that is what selects no file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<String>,
    /// The rule of `graph`, where that is what selects no file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graph: Option<String>,
}

/// An allowance no observed edge uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSlack {
    pub node: String,
    pub kind: AllowanceKind,
    pub entry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub of: Option<usize>,
}

/// A fragment entry used at some of the nodes granted it and not the rest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotConcentration {
    pub fragment: String,
    pub kind: AllowanceKind,
    pub entry: String,
    pub used_at: usize,
    pub of: usize,
}

/// `{ size }`: the entries in the baseline file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotBaseline {
    pub size: usize,
}

/// A scalar objective's number.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotMeasure {
    /// `down` or `up`.
    pub direction: String,
    #[serde(serialize_with = "js_number")]
    pub value: f64,
    #[serde(serialize_with = "js_number")]
    pub recorded: f64,
    #[serde(serialize_with = "js_number_opt")]
    pub target: Option<f64>,
    #[serde(serialize_with = "js_number")]
    pub tolerance: f64,
}

/// One objective's burn-down. What a ledger states is a number, whole in every ledger a bin
/// wrote; one edited by hand is reported as it reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotObjective {
    pub id: String,
    pub phase: Option<String>,
    #[serde(serialize_with = "js_number")]
    pub initial: f64,
    #[serde(serialize_with = "js_number")]
    pub allowed: f64,
    pub count: u64,
    #[serde(serialize_with = "js_number")]
    pub cleared: f64,
    #[serde(serialize_with = "js_number")]
    pub closed: f64,
    /// `shared`, on an objective read over the campaign's shared files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub over: Option<String>,
    pub entered: u64,
    #[serde(serialize_with = "js_number_opt")]
    pub progress: Option<f64>,
    pub last_cleared: Option<String>,
    pub concessions: u64,
    pub complete: bool,
    pub ledgered: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measure: Option<SnapshotMeasure>,
}

/// One phase of the ladder, and how many sectors stand at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotPhase {
    pub id: String,
    pub defined: bool,
    pub attested: bool,
    pub sectors: u64,
}

/// One sector: where it stands, and its residue toward its next phase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotSector {
    pub name: String,
    pub phase: Option<String>,
    pub reached: Option<String>,
    pub files: u64,
    #[serde(serialize_with = "js_number")]
    pub position: f64,
    /// One dimension per objective in window, in the order the family writes them.
    pub residue: serde_json::Map<String, serde_json::Value>,
    pub stalled: bool,
}

/// `{ files, holdouts }`: the legacy remainder, or the shared files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRemainder {
    pub files: u64,
    pub holdouts: u64,
}

/// What changed in a campaign's plan since the last `clear`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotPlan {
    pub refined: Vec<String>,
    pub changed: Vec<String>,
    pub unreceipted: Vec<String>,
}

/// One campaign's burn-down, sectors and plan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotCampaign {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub count: u64,
    #[serde(serialize_with = "js_number")]
    pub progress: f64,
    pub steps: u64,
    pub objectives: Vec<SnapshotObjective>,
    pub phases: Vec<SnapshotPhase>,
    pub sectors: Vec<SnapshotSector>,
    pub legacy: SnapshotRemainder,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<SnapshotRemainder>,
    pub plan: SnapshotPlan,
    pub stalled: bool,
    pub complete: bool,
    /// `keep` or `remove`.
    pub on_complete: String,
    pub ledgered: bool,
    /// The files that hold it (ADR 6): not all of them parsed, and what it counts may depend on it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unparsed: Vec<String>,
}

/// What `conformance --json` prints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    pub manifest: ManifestIdentity,
    pub roots: Vec<String>,
    pub files: usize,
    pub outside: usize,
    pub ok: bool,
    pub coverage: CoverageReport,
    pub conformance: ConformanceReport,
    pub residue: Residue,
    pub vacant: Vec<SnapshotVacancy>,
    pub violations: Vec<ReportedViolation>,
    pub unresolved: Vec<UnresolvedEdge>,
    /// As `check` names them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unparsed: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unread: Vec<UnreadFolder>,
    pub stale: Vec<String>,
    pub baseline: SnapshotBaseline,
    pub cycles: usize,
    pub slack: Vec<SnapshotSlack>,
    pub concentration: Vec<SnapshotConcentration>,
    pub adoption: Adoption,
    pub campaigns: Vec<SnapshotCampaign>,
}

#[cfg(test)]
mod tests {
    use super::{FamilyCoverageReport, manifest_identity};

    #[test]
    fn a_floor_is_written_as_javascript_writes_it() {
        let row = FamilyCoverageReport {
            covered: 3,
            total: 4,
            floor: Some(1.0),
            ceiling: Some(0.75),
        };
        assert_eq!(
            serde_json::to_string(&row).unwrap(),
            r#"{"covered":3,"total":4,"floor":1,"ceiling":0.75}"#
        );
    }

    #[test]
    fn the_manifest_hash_is_hex_sha256_of_the_bytes_or_empty() {
        assert_eq!(
            manifest_identity("architecture.yaml", Some(b"abc")).sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(manifest_identity("a.yaml", None).sha256, "");
    }
}
