//! `concede`: the one way growth enters a ledger, with a reason and an author
//! (`concession.service.ts`). A concession can send a sector back a phase, since its holdouts are
//! counted where they belong, and when that crosses an attested phase what was attested no longer
//! holds: the attestation is revoked, and the sector stops there again until someone attests
//! anew. These decide; the verb that concedes saves what they answer.

use std::collections::HashSet;

use goodbones_core::kernel::value::js_number;
use goodbones_core::modules::policy::domain::bound::Standing;

use super::campaign_ledgers::{CampaignLedgers, EntriesInWindow, phase_id_of};
use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledObjective};
use crate::modules::ledgers::domain::ledger::{self, root::Ledger};
use crate::modules::ledgers::domain::measure_ledger::{self, root::MeasureLedger};
use crate::modules::ledgers::domain::ports::repositories::ObjectiveLedger;
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// Who conceded, when and why.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConcessionReceipt<'r> {
    pub at: f64,
    pub by: &'r str,
    pub reason: &'r str,
}

impl<'r> ConcessionReceipt<'r> {
    pub fn for_holdouts(&self) -> ledger::root_ops::ConcessionRecord<'r> {
        let ConcessionReceipt { at, by, reason } = *self;
        ledger::root_ops::ConcessionRecord { at, by, reason }
    }

    pub fn for_measure(&self) -> measure_ledger::root_ops::ConcessionRecord<'r> {
        let ConcessionReceipt { at, by, reason } = *self;
        measure_ledger::root_ops::ConcessionRecord { at, by, reason }
    }
}

/// A sector a concession sent back: the phase the ledgers placed it at before and after, and the
/// attested phases it fell below, revoked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentBack {
    pub sector: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub revoked: Vec<String>,
}

/// For each sector, where the ledger about to be written places it against where the loaded ones
/// did. A sector it places earlier is sent back, and the live attestations of the attested phases
/// between are revoked in its record, which is returned to be saved. A sector no `clear` has
/// placed has no position to lose.
pub fn send_back_of(
    ledgers: &CampaignLedgers,
    rule: &CompiledCampaign,
    conceded: &[ConcededEntry],
    written: &ObjectiveLedger,
    revocation: &ConcessionReceipt<'_>,
) -> (Vec<SentBack>, Vec<SectorRecord>) {
    let (mut sent, mut records) = (Vec::new(), Vec::new());
    let mut seen = HashSet::new();
    for ConcededEntry { sector, .. } in conceded {
        let Some(record) = ledgers.record_of(rule, sector) else {
            continue;
        };
        if !seen.insert(sector) {
            continue;
        }
        let before = ledgers.phase_of(rule, sector);
        let after = ledgers.phase_with(rule, sector, Some(written));
        if after >= before {
            continue;
        }
        let live = record.recorded().attested;
        let revoked: Vec<String> = rule
            .phases
            .iter()
            .take(before)
            .skip(after + 1)
            .filter(|phase| phase.attested && live.contains(&phase.id))
            .map(|phase| phase.id.clone())
            .collect();
        if !revoked.is_empty() {
            records.push(record.revoking(
                &revoked,
                revocation.at,
                revocation.by,
                revocation.reason,
            ));
        }
        sent.push(SentBack {
            sector: sector.clone(),
            from: phase_id_of(rule, before),
            to: phase_id_of(rule, after),
            revoked,
        });
    }
    (sent, records)
}

/// A hit, or a scalar's rise, in its sector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConcededEntry {
    pub sector: String,
    pub entry: String,
}

/// A ledger with what was conceded in it, and what was left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Conceded<L> {
    pub ledger: L,
    pub conceded: Vec<ConcededEntry>,
    pub left: Vec<ConcededEntry>,
}

/// Whether `chosen` names the hit, by its entry or as `<sector>:<entry>`.
fn names(chosen: &str, one: &ConcededEntry) -> bool {
    chosen == one.entry
        || chosen
            .strip_prefix(&one.sector)
            .and_then(|rest| rest.strip_prefix(':'))
            .is_some_and(|rest| rest == one.entry)
}

/// The unrecorded hits joined to the ledger, each sector's with a concession naming the reason
/// and the author. `chosen` narrows to some; `sector` to one sector.
pub fn conceded_holdouts_of(
    mut ledger: Ledger,
    evaluation: &CampaignEvaluation<'_>,
    objective: &CompiledObjective,
    chosen: Option<&[String]>,
    sector: Option<&str>,
    receipt: &ConcessionReceipt<'_>,
) -> Result<Conceded<Ledger>, String> {
    let rule = evaluation.rule;
    let counted = EntriesInWindow::of(evaluation);
    let mut unrecorded = Vec::new();
    for (name, state) in &evaluation.sectors {
        if !state.counts_for(rule, &objective.id) || sector.is_some_and(|only| only != name) {
            continue;
        }
        let entries = counted.get(&objective.id, name);
        let found = ledger.reconcile(name, entries, objective.unit);
        unrecorded.extend(found.unrecorded.into_iter().map(|entry| ConcededEntry {
            sector: name.clone(),
            entry,
        }));
    }

    let unknown: Vec<&str> = chosen
        .unwrap_or_default()
        .iter()
        .filter(|chosen| !unrecorded.iter().any(|one| names(chosen, one)))
        .map(String::as_str)
        .collect();
    if !unknown.is_empty() {
        return Err(format!(
            "these are not unrecorded hits of {}/{}: {}",
            rule.id,
            objective.id,
            unknown.join(", ")
        ));
    }
    let (conceded, left): (Vec<_>, Vec<_>) = unrecorded
        .into_iter()
        .partition(|one| chosen.is_none_or(|all| all.iter().any(|chosen| names(chosen, one))));

    // They stand sector by sector, so each run is one sector's concession.
    for run in conceded.chunk_by(|left, right| left.sector == right.sector) {
        if let [first, ..] = run {
            let entries: Vec<String> = run.iter().map(|one| one.entry.clone()).collect();
            ledger.concede(&first.sector, &entries, &receipt.for_holdouts());
        }
    }
    Ok(Conceded {
        ledger,
        conceded,
        left,
    })
}

/// For a scalar objective: each sector in window whose value is worse than its record past the
/// tolerance is held to its value from now, with a concession naming the reason and the author. A
/// sector the ledger has not recorded is `clear`'s to enter first.
pub fn conceded_measures_of(
    mut ledger: MeasureLedger,
    evaluation: &CampaignEvaluation<'_>,
    objective: &CompiledObjective,
    sector: Option<&str>,
    receipt: &ConcessionReceipt<'_>,
) -> Conceded<MeasureLedger> {
    let (mut conceded, mut left) = (Vec::new(), Vec::new());
    for (name, state) in &evaluation.sectors {
        if !state.counts_for(evaluation.rule, &objective.id) {
            continue;
        }
        let value = state.values.get(&objective.id).copied();
        let Some(value) = value.filter(|value| !value.is_nan()) else {
            continue;
        };
        if ledger.standing_of(name, value, objective.tolerance) != Some(Standing::Breached) {
            continue;
        }
        let from = ledger.sectors.get(name).map_or(value, |own| own.recorded);
        let entry = ConcededEntry {
            sector: name.clone(),
            entry: format!("{} → {}", js_number(from), js_number(value)),
        };
        if sector.is_some_and(|only| only != name) {
            left.push(entry);
            continue;
        }
        ledger.concede(name, value, &receipt.for_measure());
        conceded.push(entry);
    }
    Conceded {
        ledger,
        conceded,
        left,
    }
}
