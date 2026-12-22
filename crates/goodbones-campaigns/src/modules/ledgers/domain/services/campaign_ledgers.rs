//! What the ledgers say, read the same way by every verb (`campaign-ledgers.service.ts`): the
//! ledgers, records and plans a policy was loaded with, and the phase they place a sector at.

use std::collections::HashMap;

use goodbones_core::kernel::value::js_number;

use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledObjective};
use crate::modules::detectors::domain::evaluate::distance_to_target;
use crate::modules::ledgers::domain::ledger::root::Ledger;
use crate::modules::ledgers::domain::measure_ledger::root::MeasureLedger;
use crate::modules::ledgers::domain::plan::root::PlanRecord;
use crate::modules::ledgers::domain::ports::repositories::ObjectiveLedger;
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;
use crate::modules::phases::domain::phases::{
    LEGACY_PHASE, derive_phase, done_phase_of, grows_at, window_of,
};
use crate::modules::sectors::domain::sectors::{LEGACY_SECTOR, SHARED_SECTOR, is_shared};

/// `<campaign>/<objective>`, and `<campaign>/<sector>` for a record.
pub fn ledger_key_of(campaign: &str, name: &str) -> String {
    format!("{campaign}/{name}")
}

/// Every ledger, record and plan the policy was loaded with.
#[derive(Debug, Clone, Default)]
pub struct CampaignLedgers {
    /// Keyed `<campaign>/<objective>`: the holdout ledgers, and the scalar objectives' in a map
    /// of their own.
    pub ledgers: HashMap<String, Ledger>,
    pub measure_ledgers: HashMap<String, MeasureLedger>,
    /// Keyed `<campaign>/<sector>`.
    pub sector_records: HashMap<String, SectorRecord>,
    /// What `clear` last saw of each campaign's phases, by campaign.
    pub plans: HashMap<String, PlanRecord>,
    /// The campaigns whose ledger is still in the family's first layout, and where, so `clear`
    /// can rewrite it where it now belongs.
    pub first_layout: HashMap<String, String>,
}

impl CampaignLedgers {
    pub fn ledger_of(
        &self,
        rule: &CompiledCampaign,
        objective: &CompiledObjective,
    ) -> Option<&Ledger> {
        self.ledgers.get(&ledger_key_of(&rule.id, &objective.id))
    }

    pub fn measure_ledger_of(
        &self,
        rule: &CompiledCampaign,
        objective: &CompiledObjective,
    ) -> Option<&MeasureLedger> {
        self.measure_ledgers
            .get(&ledger_key_of(&rule.id, &objective.id))
    }

    pub fn record_of(&self, rule: &CompiledCampaign, sector: &str) -> Option<&SectorRecord> {
        self.sector_records.get(&ledger_key_of(&rule.id, sector))
    }

    /// The phase the ledgers place a sector at: derived from what the last `clear` wrote — each
    /// objective's holdouts for it, a scalar's record, its own `reached` and attestations — and
    /// never from a walk.
    pub fn phase_of(&self, rule: &CompiledCampaign, sector: &str) -> usize {
        self.phase_with(rule, sector, self.record_of(rule, sector), &[])
    }

    /// [`CampaignLedgers::phase_of`], were `record` the sector's and each of `written` saved in
    /// its objective's place.
    pub fn phase_with(
        &self,
        rule: &CompiledCampaign,
        sector: &str,
        record: Option<&SectorRecord>,
        written: &[ObjectiveLedger],
    ) -> usize {
        // The shared files stand on no phase.
        if is_shared(rule, sector) {
            return done_phase_of(rule);
        }
        let record = match record {
            Some(record) if sector != LEGACY_SECTOR => record,
            _ => return LEGACY_PHASE,
        };
        let position = record.position(rule);
        let count_of = |id: &str| -> f64 {
            let Some(objective) = rule.objectives.iter().find(|one| one.id == id) else {
                return 0.0;
            };
            // A prerequisite is ledgered under the shared files, and holds this sector by what is
            // recorded there.
            let at = if objective.over_shared {
                SHARED_SECTOR
            } else {
                sector
            };
            // An objective no ledger has recorded for the sector is one it never entered. Up to
            // the phase the sector has reached, that was a window passed in one `clear` — met.
            // Past it, nothing says it is met.
            let unentered = || match (window_of(rule, objective).from, position.reached) {
                (None, _) => 0.0,
                (Some(from), Some(reached)) if from <= reached => 0.0,
                _ => 1.0,
            };
            let written = written
                .iter()
                .find(|one| one.id() == (&rule.id, &objective.id));
            if objective.measure.is_some() {
                let ledger = match written {
                    Some(ObjectiveLedger::Measure(one)) => Some(one),
                    _ => self.measure_ledger_of(rule, objective),
                };
                let own = ledger.and_then(|one| one.sectors.get(at));
                return match own {
                    None => unentered(),
                    Some(own) if own.closed.is_some() => 0.0,
                    Some(own) => distance_to_target(objective, own.recorded),
                };
            }
            let ledger = match written {
                Some(ObjectiveLedger::Holdouts(one)) => Some(one),
                _ => self.ledger_of(rule, objective),
            };
            #[expect(
                clippy::cast_precision_loss,
                reason = "a holdout count is a JavaScript number in a phase's position, far below 2^53"
            )]
            ledger
                .and_then(|one| one.sectors.get(at))
                .map_or_else(unentered, |own| own.holdouts.len() as f64)
        };
        derive_phase(rule, count_of, &position)
    }

    /// Whether the phase the ledgers place a sector at expects a scalar objective to rise: a rise
    /// there is `clear`'s to record. The shared files hold no number, so a scalar there is
    /// measured and recorded wherever it stands.
    pub fn grows_for(&self, rule: &CompiledCampaign, sector: &str, objective: &str) -> bool {
        is_shared(rule, sector) || grows_at(rule, self.phase_of(rule, sector), objective)
    }
}

/// `entriesOf` over the hits in window: each objective's entries in each sector, as they fired.
pub struct EntriesInWindow<'e>(HashMap<&'e str, HashMap<&'e str, Vec<String>>>);

impl<'e> EntriesInWindow<'e> {
    pub fn of(evaluation: &'e CampaignEvaluation<'_>) -> Self {
        let mut held: HashMap<&str, HashMap<&str, Vec<String>>> = HashMap::new();
        for hit in evaluation.hits_in_window() {
            held.entry(&hit.objective)
                .or_default()
                .entry(&hit.sector)
                .or_default()
                .push(hit.entry.clone());
        }
        Self(held)
    }

    pub fn get(&self, objective: &str, sector: &str) -> &[String] {
        self.0
            .get(objective)
            .and_then(|sectors| sectors.get(sector))
            .map_or(&[], Vec::as_slice)
    }
}

pub fn phase_id_of(rule: &CompiledCampaign, phase: usize) -> Option<String> {
    rule.phases.get(phase).map(|one| one.id.clone())
}

/// How many holdouts a reader is shown at once: the nearest, not the list.
pub const HOLDOUT_CAP: usize = 5;

/// How a scalar reads in a line.
pub fn describe_value(value: f64) -> String {
    if value.is_nan() {
        "no number".to_owned()
    } else {
        js_number(value)
    }
}
