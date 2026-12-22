//! What `conformance` says of every campaign (`snapshot-campaigns.use-case.ts`): its burn-down,
//! and where its sectors stand on its ladder.

use std::collections::HashMap;

use goodbones_core::modules::policy::domain::report::{
    SnapshotCampaign, SnapshotMeasure, SnapshotObjective, SnapshotPhase, SnapshotPlan,
    SnapshotRemainder, SnapshotSector,
};

use crate::kernel::stamps::{latest, older_than};
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledObjective};
use crate::modules::ledgers::domain::ledger::root_ops::sector_progress_of;
use crate::modules::ledgers::domain::measure_ledger::root_ops::measure_sector_progress_of;
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::domain::services::campaign_ledgers::{CampaignLedgers, phase_id_of};
use crate::modules::ledgers::domain::services::campaign_report::{
    CampaignReport, ObjectiveReport, campaign_reports_of,
};
use crate::modules::phases::domain::campaign_state::{CampaignEvaluation, SectorState};
use crate::modules::phases::domain::phases::{ladder_position_of, steps_of};
use crate::modules::sectors::domain::sectors::{LEGACY_SECTOR, SHARED_SECTOR, is_shared};

fn tally(count: usize) -> u64 {
    u64::try_from(count).unwrap_or(u64::MAX)
}

/// A holdout count off a residue, which is a whole number.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a residue is a whole, non-negative count, so the cast is exact"
)]
fn whole(count: f64) -> u64 {
    count as u64
}

fn objective_of(
    ledgers: &CampaignLedgers,
    evaluation: &CampaignEvaluation<'_>,
    objective: &CompiledObjective,
    own: Option<&ObjectiveReport>,
) -> SnapshotObjective {
    let rule = evaluation.rule;
    let count = own.map_or(0, |one| one.count);
    // What an objective with no ledger reads as; a ledger says the rest.
    #[expect(
        clippy::cast_precision_loss,
        reason = "the published snapshot carries counts as JavaScript numbers, and a count is far below 2^53"
    )]
    let bare = SnapshotObjective {
        id: objective.id.clone(),
        phase: rule
            .phases
            .iter()
            .find(|one| one.objectives.contains(&objective.id))
            .map(|one| one.id.clone()),
        over: objective.over_shared.then(|| "shared".to_owned()),
        initial: count as f64,
        allowed: 0.0,
        count: tally(count),
        cleared: 0.0,
        closed: 0.0,
        entered: 0,
        progress: (count > 0).then_some(0.0),
        last_cleared: None,
        concessions: 0,
        complete: count == 0,
        ledgered: false,
        measure: None,
    };

    if objective.measure.is_some() {
        // A scalar: the holdout counts are all 0, and the number is under `measure`. Met when
        // every sector in window is at its target.
        let measured = ledgers.measure_ledger_of(rule, objective);
        let met = objective.target.is_some()
            && own.into_iter().flat_map(|one| &one.sectors).all(|one| {
                evaluation
                    .sectors
                    .get(&one.sector)
                    .and_then(|state| state.counts.get(&objective.id))
                    .is_some_and(|distance| *distance == 0.0)
            });
        let number = own.and_then(|one| one.measure.as_ref());
        return SnapshotObjective {
            initial: 0.0,
            count: 0,
            entered: tally(measured.map_or(0, |one| one.sectors.len())),
            // No sector has entered the window: nothing has been asked yet, which is not the
            // same as done.
            progress: measured
                .filter(|one| !one.sectors.is_empty())
                .map(|one| one.progress(objective.target)),
            last_cleared: measured.and_then(|one| one.last_improved().map(ToOwned::to_owned)),
            concessions: tally(measured.map_or(0, |one| one.concessions.len())),
            complete: met,
            ledgered: measured.is_some(),
            measure: Some(SnapshotMeasure {
                direction: objective.direction.clone(),
                value: number.and_then(|one| one.value).unwrap_or(0.0),
                recorded: number
                    .and_then(|one| one.recorded)
                    .or_else(|| measured.map(|one| one.recorded()))
                    .unwrap_or(0.0),
                target: objective.target,
                tolerance: objective.tolerance,
            }),
            ..bare
        };
    }

    let Some(ledger) = ledgers.ledger_of(rule, objective) else {
        return bare;
    };
    SnapshotObjective {
        initial: ledger.initial(),
        allowed: ledger.allowed(),
        count: tally(ledger.holdouts()),
        cleared: ledger.cleared(),
        closed: ledger.closed(),
        entered: tally(ledger.sectors.len()),
        progress: (!ledger.sectors.is_empty()).then(|| ledger.progress()),
        last_cleared: ledger.last_cleared().map(ToOwned::to_owned),
        concessions: tally(ledger.concessions.len()),
        complete: ledger.is_complete(),
        ledgered: true,
        ..bare
    }
}

/// Where a sector stands on the ladder: the phases behind it, plus the share of the one it
/// stands in that the ledgers say is paid.
fn position_of(ledgers: &CampaignLedgers, rule: &CompiledCampaign, state: &SectorState) -> f64 {
    ladder_position_of(rule, state.phase, |id| {
        let Some(objective) = rule.objectives.iter().find(|one| one.id == id) else {
            return 0.0;
        };
        // A prerequisite is paid where it is ledgered: on the shared files.
        let paid_by = if objective.over_shared {
            SHARED_SECTOR
        } else {
            &state.name
        };
        if objective.measure.is_some() {
            measure_sector_progress_of(
                ledgers.measure_ledger_of(rule, objective),
                paid_by,
                objective.target,
            )
        } else {
            sector_progress_of(ledgers.ledger_of(rule, objective), paid_by)
        }
    })
}

fn sector_of(
    ledgers: &CampaignLedgers,
    now: f64,
    rule: &CompiledCampaign,
    state: &SectorState,
    position: f64,
) -> SnapshotSector {
    let record = ledgers.record_of(rule, &state.name);
    let clock = latest(
        rule.objectives
            .iter()
            .filter_map(|one| ledgers.ledger_of(rule, one)?.sectors.get(&state.name))
            .map(|own| own.last_cleared.as_str())
            .chain(record.map(SectorRecord::clock)),
    );
    let owed = state.residue.values().fold(0.0, |sum, one| sum + one);
    SnapshotSector {
        name: state.name.clone(),
        phase: phase_id_of(rule, state.phase),
        reached: record.and_then(|one| one.reached.clone()),
        files: tally(state.sector.files.len()),
        position,
        residue: state
            .residue
            .iter()
            .map(|(id, count)| {
                (
                    id.to_owned(),
                    goodbones_core::kernel::value::number_to_serde(*count),
                )
            })
            .collect(),
        stalled: owed > 0.0
            && rule
                .stale_after
                .is_some_and(|within| clock.is_some_and(|clock| older_than(clock, within, now))),
    }
}

/// The files of a sector on no rung, and its holdouts: the scalars' distances are not any.
fn remainder_of(
    rule: &CompiledCampaign,
    files: usize,
    state: Option<&SectorState>,
) -> SnapshotRemainder {
    let holdouts = state.map_or(0.0, |state| {
        state
            .residue
            .iter()
            .filter(|(id, _)| {
                !rule
                    .objectives
                    .iter()
                    .any(|one| one.measure.is_some() && one.id == **id)
            })
            .fold(0.0, |sum, (_, count)| sum + count)
    });
    SnapshotRemainder {
        files: tally(files),
        holdouts: whole(holdouts),
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "the published snapshot's counts and positions are JavaScript numbers, far below 2^53"
)]
fn snapshot_of(
    ledgers: &CampaignLedgers,
    now: f64,
    evaluation: &CampaignEvaluation<'_>,
    report: CampaignReport,
) -> SnapshotCampaign {
    let rule = evaluation.rule;
    let objectives: Vec<SnapshotObjective> = rule
        .objectives
        .iter()
        .enumerate()
        .map(|(at, one)| objective_of(ledgers, evaluation, one, report.objectives.get(at)))
        .collect();
    let total_initial = objectives
        .iter()
        .fold(0.0, |sum, one| sum + one.initial + one.allowed - one.closed);
    let count: u64 = objectives.iter().map(|one| one.count).sum();

    // The legacy and the shared files stand on no rung of their own.
    let sectors: Vec<&SectorState> = evaluation
        .sectors
        .values()
        .filter(|one| one.name != LEGACY_SECTOR && !is_shared(rule, &one.name))
        .collect();
    let steps = steps_of(rule);
    let positions: HashMap<&str, f64> = sectors
        .iter()
        .map(|state| (state.name.as_str(), position_of(ledgers, rule, state)))
        .collect();
    let at = |state: &SectorState| positions.get(state.name.as_str()).copied().unwrap_or(0.0);

    SnapshotCampaign {
        id: rule.id.clone(),
        title: rule.title.clone(),
        owner: rule.owner.clone(),
        count,
        // With a ladder, how far along it the sectors stand — a number that never falls when one
        // enters a phase, as cleared-over-ever-ledgered does each time a window is counted.
        progress: if steps > 0 && !sectors.is_empty() {
            sectors.iter().fold(0.0, |sum, state| sum + at(state)) / (steps * sectors.len()) as f64
        } else if total_initial <= 0.0 {
            1.0
        } else {
            1.0 - count as f64 / total_initial
        },
        steps: tally(steps),
        phases: rule
            .phases
            .iter()
            .enumerate()
            .map(|(index, phase)| SnapshotPhase {
                id: phase.id.clone(),
                defined: phase.is_defined(),
                attested: phase.attested,
                sectors: tally(sectors.iter().filter(|one| one.phase == index).count()),
            })
            .collect(),
        sectors: sectors
            .iter()
            .map(|state| sector_of(ledgers, now, rule, state, at(state)))
            .collect(),
        legacy: remainder_of(
            rule,
            evaluation.index.legacy.len(),
            evaluation.sectors.get(LEGACY_SECTOR),
        ),
        shared: rule
            .shared
            .as_ref()
            .and_then(|_| evaluation.sectors.get(SHARED_SECTOR))
            .map(|state| remainder_of(rule, evaluation.index.shared.len(), Some(state))),
        plan: SnapshotPlan {
            refined: report.plan.refined,
            changed: report.plan.changed,
            unreceipted: report.plan.unreceipted,
        },
        stalled: report.stalled,
        complete: report.complete,
        on_complete: rule.on_complete.clone(),
        ledgered: objectives.iter().all(|one| one.ledgered),
        objectives,
    }
}

pub fn snapshot_campaigns_use_case(
    family: &CampaignPolicy,
    now: f64,
    evaluations: &[CampaignEvaluation<'_>],
) -> Vec<SnapshotCampaign> {
    campaign_reports_of(&family.ledgers, now, evaluations)
        .into_iter()
        .zip(evaluations)
        .map(|(report, evaluation)| snapshot_of(&family.ledgers, now, evaluation, report))
        .collect()
}
