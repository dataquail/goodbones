//! `objectives clear` (`clear-objectives.use-case.ts`): the ledgers reconciled with the code
//! wherever that is not a regression, the furthest phase each sector has reached, and the plan.
//! Unrecorded growth is left where it is: `concede` is the one way it enters.

use goodbones_core::modules::policy::domain::bound::Standing;

use super::verb_failed::{VerbFailed, refuse_held};
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::detectors::domain::compile::CompiledObjective;
use crate::modules::ledgers::domain::ledger::root::Ledger;
use crate::modules::ledgers::domain::measure_ledger::root::MeasureLedger;
use crate::modules::ledgers::domain::plan::root_ops::{plan_diff_of, plan_of};
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, LedgerRepositories, ObjectiveLedger, StoreFailed,
};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::domain::services::campaign_ledgers::{EntriesInWindow, phase_id_of};
use crate::modules::ledgers::domain::services::concession::ConcessionReceipt;
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;
use crate::modules::phases::domain::phases::{is_behind, ledgered_for};
use crate::modules::sectors::domain::sectors::{LEGACY_SECTOR, is_shared};

/// A sector's record that moved, from what to what.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    pub sector: String,
    pub from: f64,
    pub to: f64,
}

/// A rise `clear` recorded: the phase that grows the objective, or `None` on the shared files,
/// which hold no number.
#[derive(Debug, Clone, PartialEq)]
pub struct Grown {
    pub moved: Moved,
    pub phase: Option<String>,
}

/// What `clear` did to a scalar objective, beside the sectors it entered, closed or re-baselined.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeasureOutcome {
    pub improved: Vec<Moved>,
    pub grown: Vec<Grown>,
    /// What the open sectors are held to, summed.
    pub recorded: f64,
}

/// `ClearOutcome`. `closed` counts holdouts, or sectors for a scalar.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClearOutcome {
    pub campaign: String,
    pub objective: String,
    pub cleared: f64,
    pub rewritten: usize,
    pub closed: f64,
    pub entered: Vec<String>,
    pub rebaselined: Vec<String>,
    pub left: usize,
    pub measure: Option<MeasureOutcome>,
}

/// What a campaign's clear is done with.
struct Clearing<'c, 'r> {
    family: &'c CampaignPolicy,
    repositories: LedgerRepositories<'c>,
    evaluation: &'c CampaignEvaluation<'r>,
    counted: EntriesInWindow<'c>,
    now: f64,
    by: &'c str,
}

fn phase_changed(phase: &PhaseRule) -> String {
    format!(
        "phase {} changed: {}",
        phase.id,
        phase.concessions.last().map_or("", |one| &one.reason)
    )
}

impl Clearing<'_, '_> {
    fn receipt<'e>(&'e self, reason: &'e str) -> ConcessionReceipt<'e> {
        ConcessionReceipt {
            at: self.now,
            by: self.by,
            reason,
        }
    }

    /// The sectors the ledger holds that the code no longer births: past every window.
    fn unborn<'l>(&self, held: impl Iterator<Item = &'l str>) -> Vec<String> {
        held.filter(|name| !self.evaluation.sectors.contains_key(*name))
            .map(ToOwned::to_owned)
            .collect()
    }

    /// A sector entering the window is recorded at its value; one inside it whose value improved
    /// past the tolerance is held to that value from now; one past it, or no longer born, is
    /// closed; and a receipted phase change re-baselines the sectors in window, with a
    /// concession. A rise is left where it is, unless the phase the ledgers place the sector at
    /// `grows` the objective: the plan is the receipt then, and the arithmetic still holds.
    fn measure(
        &self,
        objective: &CompiledObjective,
        receipted: Option<&PhaseRule>,
    ) -> Result<ClearOutcome, StoreFailed> {
        let rule = self.evaluation.rule;
        let ledgers = &self.family.ledgers;
        let id = &objective.id;
        let existing = ledgers.measure_ledger_of(rule, objective);
        let mut ledger = existing
            .cloned()
            .unwrap_or_else(|| MeasureLedger::empty(&rule.id, id, &objective.direction, self.now));
        let tolerance = objective.tolerance;
        let mut touched = existing.is_none();
        let mut closed = 0.0;
        let mut outcome = ClearOutcome::default();
        let mut measured = MeasureOutcome::default();

        for (name, state) in &self.evaluation.sectors {
            if !ledgered_for(rule, objective, name) {
                continue;
            }
            let value = state.values.get(id).copied().unwrap_or(f64::NAN);
            if !state.counts_for(rule, id) {
                // Behind the window, the record is held for the sector's return.
                if !is_behind(rule, objective, state.phase, &state.position)
                    && ledger.clear_outside(name, value)
                {
                    closed += 1.0;
                }
                continue;
            }
            let held = ledger
                .sectors
                .get(name)
                .filter(|own| own.closed.is_none())
                .map(|own| own.recorded);
            let Some(from) = held else {
                if ledger.clear_inside(name, value, tolerance, self.now, self.by) {
                    outcome.entered.push(name.clone());
                }
                continue;
            };
            if let Some(phase) = receipted {
                let reason = phase_changed(phase);
                if ledger.concede(name, value, &self.receipt(&reason).for_measure()) {
                    outcome.rebaselined.push(name.clone());
                }
                continue;
            }
            let moved = |to: f64| Moved {
                sector: name.clone(),
                from,
                to,
            };
            if ledgers.grows_for(rule, name, id)
                && ledger.standing_of(name, value, tolerance) == Some(Standing::Breached)
            {
                let phase = if is_shared(rule, name) {
                    None
                } else {
                    phase_id_of(rule, ledgers.phase_of(rule, name))
                };
                let reason = match &phase {
                    None => format!("the shared files hold no number: {id} is measured there"),
                    Some(phase) => format!("phase {phase} grows {id}"),
                };
                touched |= ledger.concede(name, value, &self.receipt(&reason).for_measure());
                measured.grown.push(Grown {
                    moved: moved(value),
                    phase,
                });
                continue;
            }
            if ledger.clear_inside(name, value, tolerance, self.now, self.by) {
                measured.improved.push(moved(value));
            }
        }

        for name in self.unborn(ledger.sectors.keys()) {
            if ledger.clear_outside(&name, f64::NAN) {
                closed += 1.0;
            }
        }

        touched |= closed > 0.0
            || !outcome.entered.is_empty()
            || !outcome.rebaselined.is_empty()
            || !measured.improved.is_empty();
        measured.recorded = ledger.recorded();
        if touched {
            self.repositories
                .ledgers
                .save(&ObjectiveLedger::Measure(ledger))?;
        }
        Ok(ClearOutcome {
            campaign: rule.id.clone(),
            objective: id.clone(),
            closed,
            measure: Some(measured),
            ..outcome
        })
    }

    fn holdouts(
        &self,
        objective: &CompiledObjective,
        receipted: Option<&PhaseRule>,
    ) -> Result<ClearOutcome, StoreFailed> {
        let rule = self.evaluation.rule;
        let id = &objective.id;
        let existing = self.family.ledgers.ledger_of(rule, objective);
        let mut ledger = existing
            .cloned()
            .unwrap_or_else(|| Ledger::empty(&rule.id, id, self.now));
        let (cleared, closed) = (ledger.cleared(), ledger.closed());
        // The oracle saves a ledger one of whose sectors was in the window, whether or not that
        // changed it: a file written another way is rewritten in the family's own.
        let mut touched = existing.is_none();
        let mut outcome = ClearOutcome::default();

        for (name, state) in &self.evaluation.sectors {
            if !ledgered_for(rule, objective, name) {
                continue;
            }
            if !state.counts_for(rule, id) {
                // Behind the window (a regression sent the sector below the phase naming it) the
                // holdouts are work still owed: held, not closed, so its initial, what it cleared
                // and what was conceded survive.
                if !is_behind(rule, objective, state.phase, &state.position) {
                    touched |= ledger.clear_outside(name);
                }
                continue;
            }
            let entries = self.counted.get(id, name);
            let known = ledger.sectors.contains_key(name);
            if let Some(phase) = receipted.filter(|_| known) {
                let drifted = ledger.reconcile(name, entries, objective.unit).drifted;
                outcome.rewritten += drifted.len();
                let reason = phase_changed(phase);
                if ledger.rebaseline(name, entries, &self.receipt(&reason).for_holdouts()) {
                    touched = true;
                    outcome.rebaselined.push(name.clone());
                }
                continue;
            }
            if !known {
                outcome.entered.push(name.clone());
            }
            outcome.rewritten += ledger.clear_inside(name, entries, objective.unit, self.now);
            touched = true;
        }

        for name in self.unborn(ledger.sectors.keys()) {
            touched |= ledger.clear_outside(&name);
        }

        let outcome = ClearOutcome {
            campaign: rule.id.clone(),
            objective: id.clone(),
            cleared: ledger.cleared() - cleared,
            closed: ledger.closed() - closed,
            left: ledger.holdouts(),
            ..outcome
        };
        if touched {
            self.repositories
                .ledgers
                .save(&ObjectiveLedger::Holdouts(ledger))?;
        }
        Ok(outcome)
    }

    /// The furthest phase each sector has reached, the plan, and the first layout's file gone.
    fn positions(&self) -> Result<(), StoreFailed> {
        let rule = self.evaluation.rule;
        for (name, state) in &self.evaluation.sectors {
            // Neither stands on the ladder, so neither has a record of reaching.
            if name == LEGACY_SECTOR || is_shared(rule, name) {
                continue;
            }
            let before = self.family.ledgers.record_of(rule, name);
            let after = match before {
                Some(record) => record.reaching(rule, state.phase, self.now),
                None => SectorRecord::empty(&rule.id, name, self.now).reaching(
                    rule,
                    state.phase,
                    self.now,
                ),
            };
            if before != Some(&after) {
                self.repositories.sector_records.save(&after)?;
            }
        }
        self.repositories.plans.save(&plan_of(rule))?;
        if self.family.ledgers.first_layout.contains_key(&rule.id) {
            self.repositories.ledgers.remove(LedgerId {
                campaign: &rule.id,
                objective: None,
            })?;
        }
        Ok(())
    }
}

/// `only` names one objective, and then no sector is placed and no plan recorded.
pub fn clear_objectives_use_case(
    family: &CampaignPolicy,
    repositories: LedgerRepositories<'_>,
    now: f64,
    evaluation: &CampaignEvaluation<'_>,
    only: Option<&str>,
    by: &str,
) -> Result<Vec<ClearOutcome>, VerbFailed> {
    refuse_held(evaluation)?;
    let rule = evaluation.rule;
    let clearing = Clearing {
        family,
        repositories,
        evaluation,
        counted: EntriesInWindow::of(evaluation),
        now,
        by,
    };
    let plan = plan_diff_of(rule, family.ledgers.plans.get(&rule.id));
    let mut outcomes = Vec::new();
    for objective in &rule.objectives {
        if only.is_some_and(|only| only != objective.id) {
            continue;
        }
        // The phase naming the objective, when it changed with a receipt.
        let receipted = rule
            .phases
            .iter()
            .find(|one| one.objectives.contains(&objective.id))
            .filter(|one| plan.changed.contains(&one.id) && !plan.unreceipted.contains(&one.id));
        outcomes.push(if objective.measure.is_some() {
            clearing.measure(objective, receipted)?
        } else {
            clearing.holdouts(objective, receipted)?
        });
    }
    if only.is_none() {
        clearing.positions()?;
    }
    Ok(outcomes)
}
