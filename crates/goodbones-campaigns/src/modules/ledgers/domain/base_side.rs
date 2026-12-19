//! The base tree's side of the nudge's exact mode, reduced to what the nudge reads
//! (`base-side.value-object.ts`): each campaign's counts per sector and its hits in window.

use std::collections::HashMap;

use super::services::campaign_ledgers::phase_id_of;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseHit {
    pub sector: String,
    pub objective: String,
    pub entry: String,
}

/// One sector as the base tree had it.
#[derive(Debug, Clone, PartialEq)]
pub struct BaseSector {
    pub counts: HashMap<String, f64>,
    /// Each scalar objective's value; `None` is no number.
    pub values: HashMap<String, Option<f64>>,
    /// `None` past every phase.
    pub phase: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BaseCampaign {
    pub id: String,
    pub sectors: HashMap<String, BaseSector>,
    /// In window, as they fired.
    pub hits: Vec<BaseHit>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BaseSide(pub Vec<BaseCampaign>);

impl BaseSide {
    pub fn of(evaluations: &[CampaignEvaluation<'_>]) -> Self {
        let campaign = |evaluation: &CampaignEvaluation<'_>| BaseCampaign {
            id: evaluation.rule.id.clone(),
            sectors: evaluation
                .sectors
                .iter()
                .map(|(name, state)| {
                    let named = |(id, value): (&str, &f64)| (id.to_owned(), *value);
                    let sector = BaseSector {
                        counts: state.counts.iter().map(named).collect(),
                        values: state
                            .values
                            .iter()
                            .map(named)
                            .map(|(id, value)| (id, Some(value).filter(|one| !one.is_nan())))
                            .collect(),
                        phase: phase_id_of(evaluation.rule, state.phase),
                    };
                    (name.clone(), sector)
                })
                .collect(),
            hits: evaluation
                .hits_in_window()
                .into_iter()
                .map(|hit| BaseHit {
                    sector: hit.sector.clone(),
                    objective: hit.objective.clone(),
                    entry: hit.entry.clone(),
                })
                .collect(),
        };
        Self(evaluations.iter().map(campaign).collect())
    }

    pub fn campaign(&self, id: &str) -> Option<&BaseCampaign> {
        self.0.iter().find(|one| one.id == id)
    }
}

impl BaseCampaign {
    pub fn count(&self, sector: &str, objective: &str) -> Option<f64> {
        let counts = &self.sectors.get(sector)?.counts;
        counts.get(objective).copied()
    }
}
