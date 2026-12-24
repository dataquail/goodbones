//! `campaigns status --sector <name>` (`view-sector.use-case.ts`): where one sector stands and
//! what holds it there, read off the tree and its ledgers.

use goodbones_core::kernel::ordering::Collation;
use goodbones_core::modules::policy::domain::report::{js_number, js_number_opt};
use serde::Serialize;

use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::ledgers::domain::services::campaign_ledgers::phase_id_of;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;
use crate::modules::phases::domain::phases::{Residue, is_open_phase};
use crate::modules::sectors::domain::sectors::SECTOR_HOLDOUT;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewedPhase {
    /// `null` past every phase.
    pub id: Option<String>,
    pub index: usize,
    pub of: usize,
    pub open: bool,
    pub attested: bool,
    pub intent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewedRevocation {
    pub at: String,
    pub by: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewedAttestation {
    pub phase: String,
    pub at: String,
    pub by: String,
    pub reason: String,
    pub revoked: Option<ViewedRevocation>,
}

/// All `null` for the sector as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewedHoldout {
    pub file: Option<String>,
    /// One-based.
    pub line: Option<i64>,
    pub subject: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewedObjective {
    pub id: String,
    pub how: String,
    pub count: usize,
    pub holdouts: Vec<ViewedHoldout>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ViewedMeasure {
    pub objective: String,
    #[serde(serialize_with = "js_number_opt")]
    pub value: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub recorded: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub target: Option<f64>,
    #[serde(serialize_with = "js_number")]
    pub tolerance: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ViewedNote {
    pub at: String,
    pub by: String,
    pub phase: Option<String>,
    pub text: String,
}

/// `SectorView`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectorView {
    pub campaign: String,
    pub sector: String,
    pub phase: ViewedPhase,
    pub reached: Option<String>,
    pub since: Option<String>,
    pub attestations: Vec<ViewedAttestation>,
    pub toward: Residue,
    pub objectives: Vec<ViewedObjective>,
    pub measures: Vec<ViewedMeasure>,
    pub notes: Vec<ViewedNote>,
    /// The files that hold the campaign, not having been parsed: what is here leaves them out.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unparsed: Vec<String>,
}

/// `None` for a sector the campaign does not birth.
pub fn view_sector_use_case(
    family: &CampaignPolicy,
    evaluation: &CampaignEvaluation<'_>,
    name: &str,
    collation: &Collation,
) -> Option<SectorView> {
    let rule = evaluation.rule;
    let state = evaluation.sectors.get(name)?;
    let record = family.ledgers.record_of(rule, name);
    let phase = rule.phases.get(state.phase);
    let in_window = || {
        state
            .in_window
            .iter()
            .filter_map(|at| rule.objectives.get(*at))
    };
    let hits = evaluation.hits_in_window();

    let objectives = in_window()
        .filter(|one| one.measure.is_none())
        .map(|objective| {
            let mut holdouts: Vec<ViewedHoldout> = hits
                .iter()
                .filter(|hit| hit.sector == name && hit.objective == objective.id)
                .map(|hit| {
                    let whole = hit.entry == SECTOR_HOLDOUT;
                    ViewedHoldout {
                        file: (!whole).then(|| hit.violation.file.clone()),
                        line: hit
                            .range
                            .filter(|_| !whole)
                            .map(|range| range.start.line + 1),
                        subject: hit.violation.subject.clone().filter(|_| !whole),
                    }
                })
                .collect();
            holdouts.sort_by(|left, right| {
                let file = |one: &ViewedHoldout| one.file.clone().unwrap_or_default();
                collation
                    .compare(&file(left), &file(right))
                    .then_with(|| left.line.unwrap_or(0).cmp(&right.line.unwrap_or(0)))
            });
            ViewedObjective {
                id: objective.id.clone(),
                how: objective.message.clone(),
                count: holdouts.len(),
                holdouts,
            }
        })
        .collect();
    let measures = in_window()
        .filter(|one| one.measure.is_some())
        .map(|objective| ViewedMeasure {
            objective: objective.id.clone(),
            value: state
                .values
                .get(&objective.id)
                .copied()
                .filter(|value| !value.is_nan()),
            recorded: family
                .ledgers
                .measure_ledger_of(rule, objective)
                .and_then(|ledger| ledger.sectors.get(name))
                .filter(|own| own.closed.is_none())
                .map(|own| own.recorded),
            target: objective.target,
            tolerance: objective.tolerance,
        })
        .collect();

    Some(SectorView {
        unparsed: evaluation.unparsed.clone(),
        campaign: rule.id.clone(),
        sector: name.to_owned(),
        phase: ViewedPhase {
            id: phase_id_of(rule, state.phase),
            index: state.phase,
            of: rule.phases.len(),
            open: phase.is_some_and(is_open_phase),
            attested: phase.is_some_and(|one| one.attested),
            intent: phase.and_then(|one| one.intent.clone()),
        },
        reached: record
            .and_then(|one| one.position(rule).reached)
            .and_then(|reached| phase_id_of(rule, reached)),
        since: record.map(|one| one.since.clone()),
        attestations: record
            .into_iter()
            .flat_map(|one| &one.attested)
            .map(|one| ViewedAttestation {
                phase: one.phase.clone(),
                at: one.at.clone(),
                by: one.by.clone(),
                reason: one.reason.clone(),
                revoked: one.revoked.as_ref().map(|two| ViewedRevocation {
                    at: two.at.clone(),
                    by: two.by.clone(),
                    reason: two.reason.clone(),
                }),
            })
            .collect(),
        toward: state.toward_next(rule),
        objectives,
        measures,
        notes: record
            .into_iter()
            .flat_map(|one| &one.notes)
            .map(|one| ViewedNote {
                at: one.at.clone(),
                by: one.by.clone(),
                phase: one.phase.clone(),
                text: one.text.clone(),
            })
            .collect(),
    })
}
