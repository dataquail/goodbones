//! The ledgers read as the policy loads (`readLedgers` in `load/extension.ts`). An absent one is
//! an objective with no ledger yet; a malformed one is refused, since reading it as empty would
//! report every hit as unrecorded growth.

use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledObjective};
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, ObjectiveLedger, ObjectiveLedgersRepository, PlansRepository,
    SectorRecordsRepository, StoredUnreadable, Unreadable,
};
use crate::modules::ledgers::domain::services::campaign_ledgers::{CampaignLedgers, ledger_key_of};
use crate::modules::ledgers::infrastructure::repositories::paths::ledger_path_of;

/// Where the family's state is kept.
#[derive(Clone, Copy)]
pub struct LedgerRepositories<'r> {
    pub ledgers: &'r dyn ObjectiveLedgersRepository,
    pub sector_records: &'r dyn SectorRecordsRepository,
    pub plans: &'r dyn PlansRepository,
}

/// The two ways a file is refused wherever it is kept; `kept` names what should be there.
fn refused_file(failure: &StoredUnreadable, kept: &str, misplaced: &str) -> String {
    let at = &failure.at;
    match &failure.reason {
        Unreadable::NotJson(detail) => format!("the ledger {at} is not JSON: {detail}"),
        Unreadable::Undecodable(detail) => {
            format!("the {kept} {at} does not decode:\n{detail}")
        }
        Unreadable::Misplaced(owner) => {
            format!("the {kept} {at} says it belongs to \"{owner}\", not \"{misplaced}\".")
        }
        Unreadable::NotFirstLayout => format!(
            "the ledger {at} is not in the family's first layout, and an objective's ledger is {misplaced}. Move it."
        ),
    }
}

/// Either kind in the other's place is refused by name: read as the wrong one it would be a
/// decode error that says nothing about why.
fn wrong_kind(from: &str, named: &str, objective: &CompiledObjective) -> String {
    if objective.measure.is_some() {
        format!(
            "the ledger {from} is a holdout ledger, and {named} is a scalar objective. Remove it and run `objectives clear` to record the number."
        )
    } else {
        format!(
            "the ledger {from} is a scalar objective's, and {named} holds out {}. Remove it and run `objectives clear`.",
            objective.holdout.as_deref().unwrap_or("matches")
        )
    }
}

fn read_objective(
    repositories: LedgerRepositories<'_>,
    ledger_dir: &str,
    campaign: &CompiledCampaign,
    objective: &CompiledObjective,
    out: &mut CampaignLedgers,
) -> Result<(), String> {
    let named = ledger_key_of(&campaign.id, &objective.id);
    let own = LedgerId {
        campaign: &campaign.id,
        objective: Some(&objective.id),
    };
    let at = ledger_path_of(ledger_dir, own);
    let measured = objective.measure.is_some();
    let mut from = at.clone();
    let mut found = repositories.ledgers.find_one(own);

    // A file in the family's first layout, one per campaign, is read as the ledger of the
    // campaign's one objective, and remembered so `clear` can rewrite it where it now belongs.
    if matches!(found, Ok(None)) && campaign.objectives.len() == 1 {
        let first = LedgerId {
            campaign: &campaign.id,
            objective: None,
        };
        from = ledger_path_of(ledger_dir, first);
        found = repositories.ledgers.find_one(first);
        if matches!(found, Ok(Some(_))) {
            out.first_layout.insert(campaign.id.clone(), from.clone());
        }
    }

    let ledger = found.map_err(|failure| match &failure.reason {
        Unreadable::Undecodable(_) | Unreadable::Misplaced(_) if failure.measure != measured => {
            wrong_kind(&from, &named, objective)
        }
        Unreadable::NotFirstLayout => refused_file(&failure, "ledger", &at),
        _ => refused_file(&failure, "ledger", &named),
    })?;
    match ledger {
        None => Ok(()),
        Some(ledger) if ledger.is_measure() != measured => {
            Err(wrong_kind(&from, &named, objective))
        }
        Some(ObjectiveLedger::Measure(ledger)) => {
            if ledger.direction != objective.direction {
                return Err(format!(
                    "the ledger {from} records {named} with `direction: {}`, and the manifest now says `{}`. A number that changed which way is better is a new objective: remove the ledger and run `objectives clear`.",
                    ledger.direction, objective.direction
                ));
            }
            out.measure_ledgers.insert(named, ledger);
            Ok(())
        }
        Some(ObjectiveLedger::Holdouts(mut ledger)) => {
            ledger.objective.clone_from(&objective.id);
            out.ledgers.insert(named, ledger);
            Ok(())
        }
    }
}

/// Every ledger, record and plan the campaigns have, or the sentence that refuses one.
pub fn read_ledgers(
    repositories: LedgerRepositories<'_>,
    ledger_dir: &str,
    campaigns: &[CompiledCampaign],
) -> Result<CampaignLedgers, String> {
    let mut out = CampaignLedgers::default();
    for campaign in campaigns {
        for objective in &campaign.objectives {
            read_objective(repositories, ledger_dir, campaign, objective, &mut out)?;
        }
        let records = repositories
            .sector_records
            .find_all(&campaign.id)
            .map_err(|failure| refused_file(&failure, "sector record", &campaign.id))?;
        for record in records {
            out.sector_records
                .insert(ledger_key_of(&campaign.id, &record.sector), record);
        }
        let plan = repositories
            .plans
            .find_one(&campaign.id)
            .map_err(|failure| refused_file(&failure, "plan record", &campaign.id))?;
        if let Some(plan) = plan {
            out.plans.insert(campaign.id.clone(), plan);
        }
    }
    Ok(out)
}
