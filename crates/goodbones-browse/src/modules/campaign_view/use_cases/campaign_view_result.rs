//! `campaigns.json` (`CampaignView` in `packages/browser/src/model/campaigns.ts`): every campaign
//! the policy declares, as the ladder the page draws, with what `campaigns` and `check` say of
//! each. It is beside the use-case and not in a domain because it carries the nudge, which is a
//! campaigns use-case's answer.

use goodbones_campaigns::modules::ledgers::domain::plan::root_ops::PlanDiff;
use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::{
    DriftReport, ObjectiveMeasure, SectorMeasure,
};
use goodbones_campaigns::modules::ledgers::use_cases::nudge_result::Nudge;
use goodbones_campaigns::modules::phases::domain::phases::Residue;
use goodbones_core::modules::policy::domain::report::{
    SnapshotRemainder, js_number, js_number_opt,
};
use serde::Serialize;

use crate::kernel::position::Position;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectiveSectorCard {
    pub sector: String,
    /// Holdouts firing now, in window.
    pub count: usize,
    /// The ledger's entries for this sector, relative to its root.
    pub holdouts: Vec<String>,
    /// Firing and not in the ledger: unrecorded growth.
    pub new: Vec<String>,
    /// In the ledger and no longer firing: cleared, waiting for `clear`.
    pub stale: Vec<String>,
    pub drifted: usize,
    pub unrecorded: bool,
    #[serde(serialize_with = "js_number_opt")]
    pub initial: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub cleared: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub closed: Option<f64>,
    pub last_cleared: Option<String>,
    pub measure: Option<SectorMeasure>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectiveCard {
    pub id: String,
    pub message: String,
    pub intent: Option<String>,
    /// `match`, `file`, `declaration`, `sector`, or `measure` for a scalar.
    pub holdout: String,
    pub phase: Option<String>,
    /// Read over the shared files, and ledgered there.
    pub prerequisite: bool,
    /// For a prerequisite: the sectors standing at the phase that names it.
    pub waiting: Vec<String>,
    pub position: Option<Position>,
    pub count: u64,
    #[serde(serialize_with = "js_number")]
    pub initial: f64,
    #[serde(serialize_with = "js_number")]
    pub allowed: f64,
    #[serde(serialize_with = "js_number")]
    pub cleared: f64,
    #[serde(serialize_with = "js_number")]
    pub closed: f64,
    /// `None` while no sector has entered the objective's window.
    #[serde(serialize_with = "js_number_opt")]
    pub progress: Option<f64>,
    pub last_cleared: Option<String>,
    pub concessions: u64,
    pub complete: bool,
    pub ledgered: bool,
    pub measure: Option<ObjectiveMeasure>,
    pub sectors: Vec<ObjectiveSectorCard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhaseCard {
    pub id: String,
    pub index: usize,
    pub defined: bool,
    pub intent: Option<String>,
    pub attested: bool,
    pub objectives: Vec<String>,
    /// The phase's own; `None` when it takes the campaign's.
    pub on_touch: Option<String>,
    pub grows: Vec<String>,
    /// Sectors derived to stand here.
    pub sectors: u64,
    pub concessions: usize,
    pub position: Option<Position>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HitCard {
    pub objective: String,
    pub file: String,
    pub subject: Option<String>,
    pub line: Option<i64>,
    pub entry: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RevocationCard {
    pub at: String,
    pub by: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttestationCard {
    pub phase: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    pub at: String,
    pub by: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked: Option<RevocationCard>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteCard {
    pub at: String,
    pub by: String,
    pub phase: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SectorCard {
    pub name: String,
    pub legacy: bool,
    /// The files every sector shares, on no phase.
    pub shared: bool,
    /// Index into `phases`; `phases.length` when every phase is done.
    pub phase: usize,
    pub phase_id: Option<String>,
    pub done: bool,
    pub reached: Option<String>,
    pub since: Option<String>,
    pub roots: Vec<String>,
    pub marker: Option<String>,
    pub files: Vec<String>,
    /// Holdouts per objective in window, and the raw counts for every objective.
    pub residue: Residue,
    pub counts: Residue,
    pub values: Residue,
    /// Phases behind it, plus the share of its current phase that is paid.
    #[serde(serialize_with = "js_number")]
    pub ladder: f64,
    pub stalled: bool,
    pub attested: Vec<AttestationCard>,
    pub notes: Vec<NoteCard>,
    pub hits: Vec<HitCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignCard {
    pub id: String,
    pub title: Option<String>,
    pub why: Option<String>,
    pub how: Option<String>,
    pub owner: Option<String>,
    pub scope: Vec<String>,
    pub perimeter: Option<String>,
    #[serde(serialize_with = "js_number_opt")]
    pub stale_after_days: Option<f64>,
    pub on_complete: String,
    pub position: Option<Position>,
    pub count: u64,
    #[serde(serialize_with = "js_number")]
    pub progress: f64,
    pub steps: u64,
    pub stalled: bool,
    pub complete: bool,
    pub ledgered: bool,
    pub missing_ledger: bool,
    pub arithmetic: bool,
    pub phases: Vec<PhaseCard>,
    pub objectives: Vec<ObjectiveCard>,
    pub sectors: Vec<SectorCard>,
    pub legacy: SnapshotRemainder,
    /// `None` for a campaign that declares no shared files.
    pub shared: Option<SnapshotRemainder>,
    pub drift: Vec<DriftReport>,
    pub plan: PlanDiff,
    /// The files that hold it, not having been parsed whole: its numbers leave out what is there, no
    /// sector of it is `done`, and the nudge does not judge it.
    pub unparsed: Vec<String>,
}

/// Version 1.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignView {
    pub version: u8,
    pub name: String,
    pub generated_at: String,
    /// Always: the family is compiled in.
    pub installed: bool,
    pub ledger_dir: String,
    pub campaigns: Vec<CampaignCard>,
    /// `campaigns status --changed` over the working tree, when the host asked git and it
    /// answered.
    pub nudge: Option<Nudge>,
}
