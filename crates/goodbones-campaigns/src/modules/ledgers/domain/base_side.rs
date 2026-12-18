//! The base tree's side of the nudge's exact mode, reduced to what the nudge reads
//! (`base-side.value-object.ts`): each campaign's counts per sector and its hits in window, small
//! enough to keep per commit.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::services::campaign_ledgers::phase_id_of;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// A number kept by its bits, so what is read back is what was written.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(from = "u64", into = "u64")]
pub struct Exact(pub f64);

impl From<u64> for Exact {
    fn from(bits: u64) -> Self {
        Self(f64::from_bits(bits))
    }
}

impl From<Exact> for u64 {
    fn from(one: Exact) -> Self {
        one.0.to_bits()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseHit {
    pub sector: String,
    pub objective: String,
    pub entry: String,
}

/// One sector as the base tree had it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseSector {
    pub counts: HashMap<String, Exact>,
    /// Each scalar objective's value; `None` is no number.
    pub values: HashMap<String, Option<Exact>>,
    /// `None` past every phase.
    pub phase: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseCampaign {
    pub id: String,
    pub sectors: HashMap<String, BaseSector>,
    /// In window, as they fired.
    pub hits: Vec<BaseHit>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BaseSide(pub Vec<BaseCampaign>);

/// A base side, and whether it is the tree's own answer for good: not one a manifest or a file
/// outside the tree had a part in, or a tool that was not there to ask.
#[derive(Debug, Clone, PartialEq)]
pub struct EvaluatedBase {
    pub side: BaseSide,
    pub settled: bool,
}

impl BaseSide {
    /// Whether every scalar objective gave a number.
    pub fn is_measured(&self) -> bool {
        let sectors = self.0.iter().flat_map(|one| one.sectors.values());
        sectors
            .flat_map(|one| one.values.values())
            .all(Option::is_some)
    }

    pub fn of(evaluations: &[CampaignEvaluation<'_>]) -> Self {
        let campaign = |evaluation: &CampaignEvaluation<'_>| BaseCampaign {
            id: evaluation.rule.id.clone(),
            sectors: evaluation
                .sectors
                .iter()
                .map(|(name, state)| {
                    let named = |(id, value): (&str, &f64)| (id.to_owned(), Exact(*value));
                    let sector = BaseSector {
                        counts: state.counts.iter().map(named).collect(),
                        values: state
                            .values
                            .iter()
                            .map(named)
                            .map(|(id, value)| (id, Some(value).filter(|one| !one.0.is_nan())))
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
        counts.get(objective).map(|one| one.0)
    }
}
