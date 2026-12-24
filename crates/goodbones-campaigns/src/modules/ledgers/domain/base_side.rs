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

/// A campaign of the base tree that files which were not parsed hold there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldBase {
    pub id: String,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BaseSide {
    pub campaigns: Vec<BaseCampaign>,
    /// Those with no side here: what was not read of them would look like the diff's own growth, so
    /// each is judged by its ledgers. Refusing instead would refuse the very change that repairs
    /// the file.
    pub held: Vec<HeldBase>,
}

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
        let (read, held): (Vec<_>, Vec<_>) =
            evaluations.iter().partition(|one| one.unparsed.is_empty());
        Self {
            campaigns: read.into_iter().map(campaign).collect(),
            held: held
                .into_iter()
                .map(|one| HeldBase {
                    id: one.rule.id.clone(),
                    files: one.unparsed.clone(),
                })
                .collect(),
        }
    }

    pub fn campaign(&self, id: &str) -> Option<&BaseCampaign> {
        self.campaigns.iter().find(|one| one.id == id)
    }
}

impl BaseCampaign {
    pub fn count(&self, sector: &str, objective: &str) -> Option<f64> {
        let counts = &self.sectors.get(sector)?.counts;
        counts.get(objective).copied()
    }
}
