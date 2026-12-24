//! `objectives concede` (`concede-objective.use-case.ts`): the unrecorded hits join the ledger,
//! or, for a scalar, each sector in window whose number is worse than its record is held to it.
//! A concession that sends a sector back below an attested phase revokes that attestation.

use super::verb_failed::{VerbFailed, refuse_held};
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::ledgers::domain::ports::repositories::{LedgerRepositories, ObjectiveLedger};
use crate::modules::ledgers::domain::services::concession::{
    Conceded, ConcededEntry, ConcessionReceipt, SentBack, conceded_holdouts_of,
    conceded_measures_of, send_back_of,
};
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// What to concede: some holdouts, or every unrecorded one; in one sector, or in each.
#[derive(Debug, Clone, Copy, Default)]
pub struct Concession<'c> {
    pub objective: &'c str,
    pub chosen: Option<&'c [String]>,
    pub sector: Option<&'c str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcedeOutcome {
    pub objective: String,
    pub conceded: Vec<ConcededEntry>,
    pub left: Vec<ConcededEntry>,
    pub sent_back: Vec<SentBack>,
}

pub fn concede_objective_use_case(
    family: &CampaignPolicy,
    repositories: LedgerRepositories<'_>,
    evaluation: &CampaignEvaluation<'_>,
    concession: Concession<'_>,
    receipt: &ConcessionReceipt<'_>,
) -> Result<ConcedeOutcome, VerbFailed> {
    refuse_held(evaluation)?;
    let rule = evaluation.rule;
    let Concession {
        objective: id,
        chosen,
        sector,
    } = concession;
    let refused = |sentence: String| Err(VerbFailed::Refused(sentence));
    let Some(objective) = rule.objectives.iter().find(|one| one.id == id) else {
        return refused(format!("no objective of {} is named \"{id}\"", rule.id));
    };
    let unledgered = || {
        VerbFailed::Refused(format!(
            "objective {}/{id} has no ledger yet; run `objectives clear {}` first.",
            rule.id, rule.id
        ))
    };

    let Conceded {
        ledger,
        conceded,
        left,
    } = if objective.measure.is_some() {
        if chosen.is_some() {
            return refused(format!(
                "{}/{id} is a scalar objective: it has no holdouts to choose among. Narrow with --sector.",
                rule.id
            ));
        }
        let ledger = family.ledgers.measure_ledger_of(rule, objective);
        let ledger = ledger.ok_or_else(unledgered)?.clone();
        let done = conceded_measures_of(ledger, evaluation, objective, sector, receipt);
        Conceded {
            ledger: ObjectiveLedger::Measure(done.ledger),
            conceded: done.conceded,
            left: done.left,
        }
    } else {
        let ledger = family.ledgers.ledger_of(rule, objective);
        let ledger = ledger.ok_or_else(unledgered)?.clone();
        let done = conceded_holdouts_of(ledger, evaluation, objective, chosen, sector, receipt)
            .map_err(VerbFailed::Refused)?;
        Conceded {
            ledger: ObjectiveLedger::Holdouts(done.ledger),
            conceded: done.conceded,
            left: done.left,
        }
    };

    if !conceded.is_empty() {
        repositories.ledgers.save(&ledger)?;
    }
    let reason = format!("conceded {id}: {}", receipt.reason);
    let revocation = ConcessionReceipt {
        reason: &reason,
        ..*receipt
    };
    let sectors: Vec<&str> = conceded.iter().map(|one| one.sector.as_str()).collect();
    let (sent_back, records) =
        send_back_of(&family.ledgers, rule, &sectors, &[ledger], &revocation);
    for record in &records {
        repositories.sector_records.save(record)?;
    }
    Ok(ConcedeOutcome {
        objective: id.to_owned(),
        conceded,
        left,
        sent_back,
    })
}
