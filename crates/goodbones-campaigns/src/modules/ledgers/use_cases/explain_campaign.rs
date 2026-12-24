//! `explain <file>`'s account of one campaign (`explain-campaign.use-case.ts`), read off its
//! evaluation and the sector's record and ledgers.

use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::phases::domain::campaign_state::{CampaignEvaluation, ObjectiveHit};
use crate::modules::phases::domain::phases::is_open_phase;
use crate::modules::sectors::domain::sectors::is_shared;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainedPhase {
    pub id: String,
    pub open: bool,
    pub attested: bool,
    pub intent: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExplainedMeasure {
    pub id: String,
    /// `NaN` where no number was measured.
    pub value: f64,
    pub recorded: Option<f64>,
    pub target: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainedHoldout {
    /// One-based; `None` for a hit at no position.
    pub line: Option<i64>,
    pub objective: String,
    pub subject: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainedObjective {
    pub id: String,
    pub firing: bool,
}

/// `CampaignExplanation`.
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignExplanation {
    pub campaign: String,
    pub name: String,
    /// How many phases the campaign has.
    pub phases: usize,
    pub sector: String,
    pub shared: bool,
    /// The phase the sector stands at, as an index.
    pub index: usize,
    pub phase: Option<ExplainedPhase>,
    pub reached: Option<String>,
    pub in_window: Vec<ExplainedObjective>,
    pub measures: Vec<ExplainedMeasure>,
    pub holdouts: Vec<ExplainedHoldout>,
    /// The files that hold the campaign, not having been parsed.
    pub unparsed: Vec<String>,
}

/// `None` for a file in no sector.
pub fn explain_campaign_use_case(
    family: &CampaignPolicy,
    evaluation: &CampaignEvaluation<'_>,
    file: &str,
) -> Option<CampaignExplanation> {
    let rule = evaluation.rule;
    let sector = evaluation.index.sector_of(file)?;
    let state = evaluation.sectors.get(&sector)?;

    let mut own: Vec<&ObjectiveHit> = evaluation
        .hits_in_window()
        .into_iter()
        .filter(|hit| hit.sector == sector && hit.violation.file == file)
        .collect();
    own.sort_by_key(|hit| hit.range.map_or(0, |range| range.start.line));
    let in_window: Vec<_> = state
        .in_window
        .iter()
        .filter_map(|at| rule.objectives.get(*at))
        .collect();

    Some(CampaignExplanation {
        unparsed: evaluation.unparsed.clone(),
        campaign: rule.id.clone(),
        name: rule.name.clone(),
        phases: rule.phases.len(),
        shared: is_shared(rule, &sector),
        index: state.phase,
        phase: rule.phases.get(state.phase).map(|phase| ExplainedPhase {
            id: phase.id.clone(),
            open: is_open_phase(phase),
            attested: phase.attested,
            intent: phase.intent.clone(),
        }),
        reached: family
            .ledgers
            .record_of(rule, &sector)
            .and_then(|record| record.reached.clone()),
        in_window: in_window
            .iter()
            .map(|one| ExplainedObjective {
                id: one.id.clone(),
                firing: own.iter().any(|hit| hit.objective == one.id),
            })
            .collect(),
        measures: in_window
            .iter()
            .filter(|one| one.measure.is_some())
            .map(|one| ExplainedMeasure {
                id: one.id.clone(),
                value: state.values.get(&one.id).copied().unwrap_or(f64::NAN),
                recorded: family
                    .ledgers
                    .measure_ledger_of(rule, one)
                    .and_then(|ledger| ledger.sectors.get(&sector))
                    .filter(|recorded| recorded.closed.is_none())
                    .map(|recorded| recorded.recorded),
                target: one.target,
            })
            .collect(),
        holdouts: own
            .iter()
            .map(|hit| ExplainedHoldout {
                line: hit.range.map(|range| range.start.line + 1),
                objective: hit.objective.clone(),
                subject: hit.violation.subject.clone(),
            })
            .collect(),
        sector,
    })
}
