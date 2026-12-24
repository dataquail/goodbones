//! `campaigns note` (`note-sector.use-case.ts`): a dated remark for the next person or agent to
//! touch the sector, recorded under the phase it was left at.

use goodbones_core::kernel::clock::iso_instant;

use super::verb_failed::{VerbFailed, refuse_held};
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use crate::modules::ledgers::domain::sector_record::root::{Note, SectorRecord};
use crate::modules::ledgers::domain::services::campaign_ledgers::phase_id_of;
use crate::modules::ledgers::infrastructure::repositories::paths::sector_record_path_of;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// Answers where the record was saved.
pub fn note_sector_use_case(
    family: &CampaignPolicy,
    repositories: LedgerRepositories<'_>,
    now: f64,
    evaluation: &CampaignEvaluation<'_>,
    sector: &str,
    text: &str,
    by: &str,
) -> Result<String, VerbFailed> {
    refuse_held(evaluation)?;
    let rule = evaluation.rule;
    let Some(state) = evaluation.sectors.get(sector) else {
        return Err(VerbFailed::Refused(format!(
            "campaign {} has no sector named \"{sector}\"",
            rule.id
        )));
    };
    let record = family
        .ledgers
        .record_of(rule, sector)
        .cloned()
        .unwrap_or_else(|| SectorRecord::empty(&rule.id, sector, now))
        .noting(Note {
            at: iso_instant(now),
            by: by.to_owned(),
            phase: phase_id_of(rule, state.phase),
            text: text.to_owned(),
            fresh: true,
        })
        .map_err(VerbFailed::Refused)?;
    repositories.sector_records.save(&record)?;
    Ok(sector_record_path_of(&family.ledger_dir, &rule.id, sector))
}
