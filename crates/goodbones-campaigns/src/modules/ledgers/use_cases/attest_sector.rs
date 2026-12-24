//! `campaigns attest` (`attest-sector.use-case.ts`): a step no detector sees is recorded done for
//! a sector, with a reason and evidence, and only while the sector stands at that phase, so it
//! cannot be recorded ahead and passed through on arrival.

use goodbones_core::kernel::clock::iso_instant;

use super::verb_failed::{VerbFailed, refuse_held};
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::ledgers::domain::ports::repositories::LedgerRepositories;
use crate::modules::ledgers::domain::sector_record::root::{Attestation, SectorRecord};
use crate::modules::ledgers::domain::services::campaign_ledgers::phase_id_of;
use crate::modules::ledgers::infrastructure::repositories::paths::sector_record_path_of;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// What is attested, why, and by whom.
#[derive(Debug, Clone, Copy)]
pub struct AttestedStep<'a> {
    pub phase: &'a str,
    pub reason: &'a str,
    pub evidence: Option<&'a str>,
    pub by: &'a str,
}

/// Answers where the record was saved.
pub fn attest_sector_use_case(
    family: &CampaignPolicy,
    repositories: LedgerRepositories<'_>,
    now: f64,
    evaluation: &CampaignEvaluation<'_>,
    sector: &str,
    step: &AttestedStep<'_>,
) -> Result<String, VerbFailed> {
    refuse_held(evaluation)?;
    let rule = evaluation.rule;
    let refused = |sentence: String| Err(VerbFailed::Refused(sentence));
    let id = step.phase;
    let Some(state) = evaluation.sectors.get(sector) else {
        return refused(format!(
            "campaign {} has no sector named \"{sector}\"",
            rule.id
        ));
    };
    let Some(phase) = rule.phases.iter().find(|one| one.id == id) else {
        return refused(format!("campaign {} has no phase \"{id}\"", rule.id));
    };
    if !phase.attested {
        return refused(format!(
            "phase {id} is not an attested phase; its objectives decide when a sector leaves it."
        ));
    }
    let current = phase_id_of(rule, state.phase);
    if current.as_deref() != Some(id) {
        return refused(format!(
            "sector {sector} stands at {}, not {id}. An attestation is accepted only while the sector is at that phase.",
            current.as_deref().unwrap_or("the end")
        ));
    }

    let record = family
        .ledgers
        .record_of(rule, sector)
        .cloned()
        .unwrap_or_else(|| SectorRecord::empty(&rule.id, sector, now))
        .attesting(Attestation {
            phase: id.to_owned(),
            reason: step.reason.to_owned(),
            evidence: step.evidence.map(ToOwned::to_owned),
            at: iso_instant(now),
            by: step.by.to_owned(),
            revoked: None,
        });
    repositories.sector_records.save(&record)?;
    Ok(sector_record_path_of(&family.ledger_dir, &rule.id, sector))
}
