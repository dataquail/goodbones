//! What a `clear` records of where each sector stands (`preview-sector-moves.use-case.ts`): the
//! sectors the working tree carried to another phase than the one the ledgers the policy was
//! loaded with placed them at.

use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::ledgers::domain::services::campaign_ledgers::phase_id_of;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;
use crate::modules::sectors::domain::sectors::{LEGACY_SECTOR, is_shared};

/// `SectorMove`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectorMove {
    pub campaign: String,
    pub sector: String,
    /// `None` past every phase.
    pub from: Option<String>,
    pub to: Option<String>,
    pub back: bool,
    /// The defined phases it went through in one step: nothing there was ever counted for it.
    pub passed: Vec<String>,
}

pub fn preview_sector_moves_use_case(
    family: &CampaignPolicy,
    evaluation: &CampaignEvaluation<'_>,
) -> Vec<SectorMove> {
    let rule = evaluation.rule;
    let mut moves = Vec::new();
    for (name, state) in &evaluation.sectors {
        if name == LEGACY_SECTOR || is_shared(rule, name) {
            continue;
        }
        // A sector no `clear` has placed has not moved: it is placed.
        let Some(record) = family.ledgers.record_of(rule, name) else {
            continue;
        };
        // Where the ledgers place it. Or, when that is where the tree has it already (an
        // attestation since the last `clear` moved it there), the furthest phase the record says
        // it reached, which this `clear` advances.
        let placed = family.ledgers.phase_of(rule, name);
        let from = match record.position(rule).reached {
            Some(reached) if placed == state.phase => reached.min(placed),
            _ => placed,
        };
        if from == state.phase {
            continue;
        }
        moves.push(SectorMove {
            campaign: rule.id.clone(),
            sector: name.clone(),
            from: phase_id_of(rule, from),
            to: phase_id_of(rule, state.phase),
            back: state.phase < from,
            passed: rule
                .phases
                .iter()
                .take(state.phase)
                .skip(from + 1)
                .filter(|phase| phase.is_defined())
                .map(|phase| phase.id.clone())
                .collect(),
        });
    }
    moves
}
