//! The report `check` reads (`campaign-report.service.ts`): each campaign's hits in window held
//! to its ledgers, what is new, stale, unrecorded or unmeasured, and why it fails.

use std::collections::{HashMap, HashSet};

use indexmap::IndexSet;

use goodbones_core::kernel::value::js_number;
use goodbones_core::modules::policy::domain::bound::Standing;
use goodbones_core::modules::policy::domain::report::js_number_opt;
use serde::Serialize;

use super::campaign_ledgers::{CampaignLedgers, describe_value, phase_id_of};
use crate::kernel::stamps::{latest, older_than, sorted_unique};
use crate::modules::detectors::domain::compile::CompiledObjective;
use crate::modules::ledgers::domain::ledger::root::Ledger;
use crate::modules::ledgers::domain::measure_ledger::root::MeasureLedger;
use crate::modules::ledgers::domain::plan::root_ops::{PlanDiff, plan_diff_of};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::phases::domain::campaign_state::{CampaignEvaluation, Missed, ObjectiveHit};
use crate::modules::phases::domain::phases::{Residue, is_behind, ledgered_for};
use crate::modules::sectors::domain::sectors::{
    SECTOR_HOLDOUT, is_shared, relative_to, root_of, sector_named,
};

/// For a scalar objective in one sector: the value measured, the value the ledger holds the
/// sector to (`null` before `clear` records it), and where the one stands against the other.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectorMeasure {
    #[serde(serialize_with = "js_number_opt")]
    pub value: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub recorded: Option<f64>,
    pub standing: &'static str,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct SectorObjectiveReport {
    pub sector: String,
    pub count: usize,
    /// Entries the ledger does not carry — unrecorded growth.
    pub new: Vec<String>,
    /// Holdouts no entry produces — cleared, and waiting for `clear`.
    pub stale: Vec<String>,
    pub drifted: usize,
    /// The sector is in the objective's window and the ledger has not seen it.
    pub unrecorded: bool,
    pub arithmetic: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<SectorMeasure>,
}

/// For a scalar objective: its number across the sectors in window.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ObjectiveMeasure {
    pub direction: String,
    #[serde(serialize_with = "js_number_opt")]
    pub value: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub recorded: Option<f64>,
    #[serde(serialize_with = "js_number_opt")]
    pub target: Option<f64>,
    #[serde(serialize_with = "goodbones_core::modules::policy::domain::report::js_number")]
    pub tolerance: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ObjectiveReport {
    pub id: String,
    pub count: usize,
    pub ledgered: bool,
    pub sectors: Vec<SectorObjectiveReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measure: Option<ObjectiveMeasure>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SectorReport {
    pub name: String,
    pub phase: Option<String>,
    pub reached: Option<String>,
    pub files: usize,
    pub residue: Residue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportedEntry {
    pub objective: String,
    pub sector: String,
    pub entry: String,
}

/// An entry a ledger carries that is not found in `file`, where a script was refused that may be the
/// component's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReportedMiss {
    pub objective: String,
    pub sector: String,
    pub entry: String,
    pub file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unmeasured {
    pub objective: String,
    pub sector: String,
}

/// A file two sectors claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DriftReport {
    pub file: String,
    pub sectors: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CampaignReport {
    pub id: String,
    /// Holdouts in window, every objective and sector summed.
    pub count: usize,
    pub new: Vec<ReportedEntry>,
    pub stale: Vec<ReportedEntry>,
    pub drifted: usize,
    /// No ledger for an objective with hits, or a sector in window the ledger has not seen:
    /// `objectives clear` has not been run.
    pub missing_ledger: bool,
    /// Scalar objectives that measured no number in a sector in window.
    pub unmeasured: Vec<Unmeasured>,
    pub arithmetic: bool,
    pub complete: bool,
    pub stalled: bool,
    pub on_complete: String,
    pub objectives: Vec<ObjectiveReport>,
    pub sectors: Vec<SectorReport>,
    pub drift: Vec<DriftReport>,
    pub plan: PlanDiff,
    /// The files that hold it: it was not compared with its ledgers, and its counts are of what
    /// could be read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unparsed: Vec<String>,
    /// What its ledgers carry of those of them that may be valid, and is not found there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missed: Vec<ReportedMiss>,
}

/// The way through for a component that is valid, and whose entries are gone for good.
pub const BY_HAND: &str = "Fix the script. If the component is valid as it is and they are gone for good, take them out of the ledger by hand: remove a holdout and add 1 to `cleared` of its sector, or set `recorded` to the new value and add the difference to `improved`.";

impl CampaignReport {
    /// The files that hold it whatever a ledger carries.
    pub fn refused(&self) -> Vec<&str> {
        let is_missed = |file: &&String| self.missed.iter().any(|one| one.file == **file);
        let refused = self.unparsed.iter().filter(|file| !is_missed(file));
        refused.map(String::as_str).collect()
    }

    /// The report of a campaign held by files that were not parsed. What is not found may be there,
    /// and what is found may not be new: nothing it says of a ledger can be relied on.
    fn held_by(mut self, unparsed: &[String], missed: &[Missed]) -> Self {
        if unparsed.is_empty() {
            return self;
        }
        self.unparsed = unparsed.to_vec();
        self.missed = missed
            .iter()
            .map(|one| ReportedMiss {
                objective: one.objective.clone(),
                sector: one.sector.clone(),
                entry: one.entry.clone(),
                file: one.file.clone(),
            })
            .collect();
        self.new.clear();
        self.stale.clear();
        self.unmeasured.clear();
        self.drifted = 0;
        self.missing_ledger = false;
        self.complete = false;
        for sector in self.objectives.iter_mut().flat_map(|one| &mut one.sectors) {
            sector.new.clear();
            sector.stale.clear();
            sector.drifted = 0;
            sector.unrecorded = false;
        }
        self
    }
}

/// Hits in window, by objective and sector.
type Counted<'h> = HashMap<(&'h str, &'h str), Vec<&'h ObjectiveHit>>;

fn counted_of<'h>(evaluation: &'h CampaignEvaluation<'_>) -> Counted<'h> {
    let mut out: Counted<'h> = HashMap::new();
    for hit in evaluation.hits_in_window() {
        out.entry((&hit.objective, &hit.sector))
            .or_default()
            .push(hit);
    }
    out
}

fn entries_in(counted: &Counted<'_>, objective: &str, sector: &str) -> Vec<String> {
    counted
        .get(&(objective, sector))
        .into_iter()
        .flatten()
        .map(|hit| hit.entry.clone())
        .collect()
}

/// One campaign's report as it is gathered.
struct Gathering<'g, 'r> {
    ledgers: &'g CampaignLedgers,
    evaluation: &'g CampaignEvaluation<'r>,
    missing_ledger: bool,
    unmeasured: Vec<Unmeasured>,
    scalar_new: Vec<ReportedEntry>,
    scalar_stale: Vec<ReportedEntry>,
}

/// A sector whose value no open record holds.
fn unrecorded_sector(name: &str, answered: Option<f64>) -> SectorObjectiveReport {
    SectorObjectiveReport {
        sector: name.to_owned(),
        unrecorded: true,
        arithmetic: true,
        measure: Some(SectorMeasure {
            value: answered,
            recorded: None,
            standing: if answered.is_none() {
                "unmeasured"
            } else {
                "unrecorded"
            },
        }),
        ..SectorObjectiveReport::default()
    }
}

/// How a sector's value stands against its record, as the report names it.
fn standing_of(
    ledger: &MeasureLedger,
    name: &str,
    answered: Option<f64>,
    tolerance: f64,
) -> &'static str {
    let Some(measured) = answered else {
        return "unmeasured";
    };
    match ledger.standing_of(name, measured, tolerance) {
        None => "unrecorded",
        Some(Standing::Within) => "within",
        Some(Standing::Breached) => "breached",
        Some(Standing::Surpassed) => "surpassed",
    }
}

impl Gathering<'_, '_> {
    /// A scalar objective, reconciled per sector against its ledger. A value worse than the
    /// record past the tolerance is growth `concede` records; better past it, progress `clear`
    /// records. A rise in a phase that `grows` the objective is on the `clear` side: the plan
    /// expected it, and the ledger is only behind.
    fn scalar(&mut self, objective: &CompiledObjective) -> ObjectiveReport {
        let rule = self.evaluation.rule;
        let ledger = self.ledgers.measure_ledger_of(rule, objective);
        let entry = |sector: &str, entry: String| ReportedEntry {
            objective: objective.id.clone(),
            sector: sector.to_owned(),
            entry,
        };
        // The whole ledger's, stated beside each sector of it: worked out once, not per sector.
        let arithmetic = ledger.is_none_or(MeasureLedger::arithmetic_holds);
        let mut sectors = Vec::new();
        let (mut value, mut recorded) = (Some(0.0), Some(0.0));

        for (name, state) in &self.evaluation.sectors {
            if !ledgered_for(rule, objective, name) {
                continue;
            }
            let measured = state.values.get(&objective.id).copied().unwrap_or(f64::NAN);
            let answered = (!measured.is_nan()).then_some(measured);
            let own = ledger.and_then(|one| one.sectors.get(name));

            if !state.counts_for(rule, &objective.id) {
                // Behind the window: the record is held for the sector's return. Past it: a
                // record still open is closed by `clear`.
                if own.is_some_and(|own| own.closed.is_none())
                    && !is_behind(rule, objective, state.phase, &state.position)
                {
                    self.scalar_stale.push(entry(
                        name,
                        format!("left the window at {}", describe_value(measured)),
                    ));
                }
                continue;
            }

            if answered.is_none() {
                self.unmeasured.push(Unmeasured {
                    objective: objective.id.clone(),
                    sector: name.clone(),
                });
            }
            value = value.zip(answered).map(|(sum, one)| sum + one);

            let (Some(ledger), Some(own)) = (ledger, own.filter(|own| own.closed.is_none())) else {
                self.missing_ledger = true;
                recorded = None;
                sectors.push(unrecorded_sector(name, answered));
                continue;
            };
            recorded = recorded.map(|sum| sum + own.recorded);

            let standing = standing_of(ledger, name, answered, objective.tolerance);
            let grown = standing == "breached" && self.ledgers.grows_for(rule, name, &objective.id);
            let line = format!(
                "measured {}, recorded {}{}",
                describe_value(measured),
                js_number(own.recorded),
                match (grown, is_shared(rule, name)) {
                    (false, _) => "",
                    (true, true) => " — measured, not held",
                    (true, false) => " — a rise its phase grows",
                }
            );
            let is_new = standing == "breached" && !grown;
            let is_stale = standing == "surpassed" || grown;
            if is_new {
                self.scalar_new.push(entry(name, line.clone()));
            }
            if is_stale {
                self.scalar_stale.push(entry(name, line.clone()));
            }
            let listed = |holds: bool| {
                if holds {
                    vec![line.clone()]
                } else {
                    Vec::new()
                }
            };
            sectors.push(SectorObjectiveReport {
                sector: name.clone(),
                new: listed(is_new),
                stale: listed(is_stale),
                arithmetic,
                measure: Some(SectorMeasure {
                    value: answered,
                    recorded: Some(own.recorded),
                    standing,
                }),
                ..SectorObjectiveReport::default()
            });
        }

        // Sectors the ledger records that the code no longer births: closed on the next `clear`,
        // stale until then.
        for (name, own) in ledger.iter().flat_map(|one| one.sectors.iter()) {
            if !self.evaluation.sectors.contains_key(name) && own.closed.is_none() {
                self.scalar_stale
                    .push(entry(name, "no longer a sector".to_owned()));
            }
        }

        ObjectiveReport {
            id: objective.id.clone(),
            count: 0,
            ledgered: ledger.is_some(),
            sectors,
            measure: Some(ObjectiveMeasure {
                direction: objective.direction.clone(),
                value,
                recorded,
                target: objective.target,
                tolerance: objective.tolerance,
            }),
        }
    }

    fn holdouts(
        &mut self,
        objective: &CompiledObjective,
        counted: &Counted<'_>,
    ) -> ObjectiveReport {
        let rule = self.evaluation.rule;
        let ledger = self.ledgers.ledger_of(rule, objective);
        let mut sectors = Vec::new();

        for (name, state) in &self.evaluation.sectors {
            if !ledgered_for(rule, objective, name) {
                continue;
            }
            let carried = ledger.and_then(|one| one.sectors.get(name));
            if !state.counts_for(rule, &objective.id) {
                // Past the window: what the ledger still carries is closed by `clear`, and
                // nothing here counts. Behind it, the holdouts are work still owed, held as they
                // are until the sector returns.
                if let (Some(ledger), Some(own)) = (ledger, carried)
                    && !own.holdouts.is_empty()
                    && !is_behind(rule, objective, state.phase, &state.position)
                {
                    sectors.push(SectorObjectiveReport {
                        sector: name.clone(),
                        stale: own.holdouts.clone(),
                        arithmetic: ledger.sector_arithmetic_holds(name),
                        ..SectorObjectiveReport::default()
                    });
                }
                continue;
            }

            let entries = entries_in(counted, &objective.id, name);
            let Some(ledger) = ledger.filter(|_| carried.is_some()) else {
                if !entries.is_empty() || ledger.is_some() {
                    self.missing_ledger = true;
                }
                sectors.push(SectorObjectiveReport {
                    sector: name.clone(),
                    count: entries.len(),
                    new: sorted_unique(entries),
                    unrecorded: true,
                    arithmetic: true,
                    ..SectorObjectiveReport::default()
                });
                continue;
            };
            let found = ledger.reconcile(name, &entries, objective.unit);
            sectors.push(SectorObjectiveReport {
                sector: name.clone(),
                count: entries.len(),
                new: found.unrecorded,
                stale: found.stale,
                drifted: found.drifted.len(),
                arithmetic: ledger.sector_arithmetic_holds(name),
                ..SectorObjectiveReport::default()
            });
        }

        // Sectors the ledger carries that the code no longer births.
        for (name, own) in ledger.iter().flat_map(|one| one.sectors.iter()) {
            if !self.evaluation.sectors.contains_key(name) && !own.holdouts.is_empty() {
                sectors.push(SectorObjectiveReport {
                    sector: name.to_owned(),
                    stale: own.holdouts.clone(),
                    arithmetic: true,
                    ..SectorObjectiveReport::default()
                });
            }
        }

        ObjectiveReport {
            id: objective.id.clone(),
            count: sectors.iter().map(|one| one.count).sum(),
            ledgered: ledger.is_some(),
            sectors,
            measure: None,
        }
    }
}

/// The entries a pick reads off every holdout objective, flattened.
fn flat(
    objectives: &[ObjectiveReport],
    pick: impl Fn(&SectorObjectiveReport) -> &Vec<String>,
) -> Vec<ReportedEntry> {
    let mut out = Vec::new();
    for objective in objectives {
        for one in objective.sectors.iter().filter(|one| one.measure.is_none()) {
            out.extend(pick(one).iter().map(|entry| ReportedEntry {
                objective: objective.id.clone(),
                sector: one.sector.clone(),
                entry: entry.clone(),
            }));
        }
    }
    out
}

/// A scalar short of its target is stalled when its record has not improved, and no sector has
/// been attested or noted, within the campaign's `staleAfter`.
fn is_measure_stalled(
    stale_after: Option<f64>,
    ledger: &MeasureLedger,
    now: f64,
    sector_clock: Option<&str>,
) -> bool {
    let stamps = [
        Some(ledger.created.as_str()),
        ledger.last_improved(),
        sector_clock,
    ];
    stale_after.is_some_and(|within| {
        latest(stamps.into_iter().flatten()).is_some_and(|last| older_than(last, within, now))
    })
}

fn campaign_report_of(
    ledgers: &CampaignLedgers,
    now: f64,
    evaluation: &CampaignEvaluation<'_>,
) -> CampaignReport {
    let rule = evaluation.rule;
    let counted = counted_of(evaluation);
    let mut gathering = Gathering {
        ledgers,
        evaluation,
        missing_ledger: false,
        unmeasured: Vec::new(),
        scalar_new: Vec::new(),
        scalar_stale: Vec::new(),
    };
    let objectives: Vec<ObjectiveReport> = rule
        .objectives
        .iter()
        .map(|objective| {
            if objective.measure.is_some() {
                gathering.scalar(objective)
            } else {
                gathering.holdouts(objective, &counted)
            }
        })
        .collect();
    let Gathering {
        missing_ledger,
        unmeasured,
        scalar_new,
        scalar_stale,
        ..
    } = gathering;

    let held: Vec<&Ledger> = rule
        .objectives
        .iter()
        .filter_map(|one| ledgers.ledger_of(rule, one))
        .collect();
    let measures: Vec<(&CompiledObjective, &MeasureLedger)> = rule
        .objectives
        .iter()
        .filter_map(|one| {
            ledgers
                .measure_ledger_of(rule, one)
                .map(|ledger| (one, ledger))
        })
        .collect();

    // A targeted scalar is met in every sector in window when its distance is 0 there; a
    // standing one never holds a campaign open.
    let short = |objective: &CompiledObjective| {
        objective.target.is_some()
            && evaluation.sectors.values().any(|state| {
                state.counts_for(rule, &objective.id)
                    && state.counts.get(&objective.id).copied().unwrap_or(0.0) > 0.0
            })
    };
    let scalars_met = !rule
        .objectives
        .iter()
        .any(|one| one.measure.is_some() && short(one));
    let sector_clock = latest(
        evaluation
            .sectors
            .keys()
            .filter_map(|name| ledgers.record_of(rule, name))
            .map(SectorRecord::clock),
    );
    let count = objectives.iter().map(|one| one.count).sum();

    CampaignReport {
        id: rule.id.clone(),
        count,
        new: [flat(&objectives, |one| &one.new), scalar_new].concat(),
        stale: [flat(&objectives, |one| &one.stale), scalar_stale].concat(),
        drifted: objectives
            .iter()
            .flat_map(|one| &one.sectors)
            .map(|one| one.drifted)
            .sum(),
        missing_ledger,
        arithmetic: held.iter().all(|one| one.arithmetic_holds())
            && measures.iter().all(|(_, one)| one.arithmetic_holds()),
        complete: count == 0
            && held.iter().all(|one| one.is_complete())
            && scalars_met
            && unmeasured.is_empty(),
        unmeasured,
        stalled: held
            .iter()
            .any(|one| one.is_stalled(rule.stale_after, now, sector_clock))
            || measures.iter().any(|(objective, ledger)| {
                short(objective) && is_measure_stalled(rule.stale_after, ledger, now, sector_clock)
            }),
        on_complete: rule.on_complete.clone(),
        objectives,
        sectors: evaluation
            .sectors
            .values()
            .map(|state| SectorReport {
                name: state.name.clone(),
                phase: phase_id_of(rule, state.phase),
                reached: ledgers
                    .record_of(rule, &state.name)
                    .and_then(|record| record.reached.clone()),
                files: state.sector.files.len(),
                residue: state.residue.clone(),
            })
            .collect(),
        drift: evaluation
            .index
            .drift
            .iter()
            .map(|one| DriftReport {
                file: one.file.clone(),
                sectors: one.sectors.clone(),
            })
            .collect(),
        plan: plan_diff_of(rule, ledgers.plans.get(&rule.id)),
        unparsed: Vec::new(),
        missed: Vec::new(),
    }
    .held_by(&evaluation.unparsed, &evaluation.missed)
}

/// Whether a ledger's entry is about this file, or may be. Where the sector is gone, its root is
/// too, and the entry is compared with the end of the path.
fn is_about(evaluation: &CampaignEvaluation<'_>, stale: &ReportedEntry, file: &str) -> bool {
    let named = |relative: &str| {
        stale
            .entry
            .strip_prefix(relative)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('#'))
    };
    let is_whole = stale.entry == SECTOR_HOLDOUT
        || evaluation
            .rule
            .objectives
            .iter()
            .any(|one| one.id == stale.objective && one.measure.is_some());

    match sector_named(&evaluation.index, &stale.sector) {
        Some(sector) if is_whole => sector.files.iter().any(|one| one == file),
        Some(sector) => named(relative_to(file, root_of(&sector, file))),
        None => {
            !is_whole
                && std::iter::once(file)
                    .chain(
                        file.match_indices('/')
                            .filter_map(|(at, _)| file.get(at + 1..)),
                    )
                    .any(named)
        }
    }
}

/// What `clear` would drop from a ledger, or record as better, because of what is not found in one
/// of the `unsure` files. Asked of a campaign before anything holds it.
pub fn missed_of(
    ledgers: &CampaignLedgers,
    now: f64,
    evaluation: &CampaignEvaluation<'_>,
    unsure: &[&String],
) -> Vec<Missed> {
    let rule = evaluation.rule;
    let births = rule.births_by_a_parse();
    let asks = |id: &str| {
        let mut own = rule.objectives.iter().filter(|one| one.id == id);
        births || own.any(CompiledObjective::reads_a_parse)
    };
    if unsure.is_empty() {
        return Vec::new();
    }
    campaign_report_of(ledgers, now, evaluation)
        .stale
        .into_iter()
        .filter(|one| asks(&one.objective))
        .filter_map(|one| {
            let own = unsure.iter().find(|file| is_about(evaluation, &one, file));
            // What is not found may have born a sector, and then moved what any file had in it.
            let file = own.or_else(|| unsure.first().filter(|_| births))?;
            Some(Missed {
                file: (*file).clone(),
                objective: one.objective,
                sector: one.sector,
                entry: one.entry,
            })
        })
        .collect()
}

/// `campaignReportsOf`.
pub fn campaign_reports_of(
    ledgers: &CampaignLedgers,
    now: f64,
    evaluations: &[CampaignEvaluation<'_>],
) -> Vec<CampaignReport> {
    evaluations
        .iter()
        .map(|one| campaign_report_of(ledgers, now, one))
        .collect()
}

/// A hit in window, and whether a ledger carries it, exactly or by anchor.
#[derive(Debug, Clone, Copy)]
pub struct LedgeredHit<'h> {
    pub hit: &'h ObjectiveHit,
    pub ledgered: bool,
}

/// Every hit in window, campaign by campaign, each held to its ledger. Of a campaign held by files
/// that were not parsed, only those a ledger carries: the others may be growth or not.
pub fn ledgered_hits_of<'h>(
    ledgers: &CampaignLedgers,
    evaluations: &'h [CampaignEvaluation<'_>],
) -> Vec<LedgeredHit<'h>> {
    let mut out = Vec::new();
    for evaluation in evaluations {
        let rule = evaluation.rule;
        let counted = counted_of(evaluation);
        let mut carried: HashSet<(&str, &str, String)> = HashSet::new();
        for (objective, sector) in counted.keys() {
            let Some(found) = rule.objectives.iter().find(|one| one.id == *objective) else {
                continue;
            };
            let Some(ledger) = ledgers.ledger_of(rule, found) else {
                continue;
            };
            let entries = entries_in(&counted, objective, sector);
            carried.extend(
                ledger
                    .reconcile(sector, &entries, found.unit)
                    .ledgered
                    .into_iter()
                    .map(|entry| (*objective, *sector, entry)),
            );
        }
        out.extend(
            evaluation
                .hits_in_window()
                .into_iter()
                .map(|hit| LedgeredHit {
                    hit,
                    ledgered: carried.contains(&(
                        hit.objective.as_str(),
                        hit.sector.as_str(),
                        hit.entry.clone(),
                    )),
                })
                .filter(|one| one.ledgered || evaluation.unparsed.is_empty()),
        );
    }
    out
}

impl SectorObjectiveReport {
    /// Whether this is a window no ledger has recorded the sector in, and there is something to
    /// record.
    pub fn enters(&self, objective: &ObjectiveReport) -> bool {
        self.unrecorded && (self.count > 0 || objective.ledgered || self.measure.is_some())
    }
}

/// The sectors standing in a window no ledger has recorded for them, each with the phase it is
/// at.
pub fn unrecorded_sectors_of(campaign: &CampaignReport) -> Vec<String> {
    let names: IndexSet<&str> = campaign
        .objectives
        .iter()
        .flat_map(|objective| {
            let entering = objective.sectors.iter().filter(|one| one.enters(objective));
            entering.map(|one| one.sector.as_str())
        })
        .collect();
    let phases: HashMap<&str, Option<&String>> = campaign
        .sectors
        .iter()
        .map(|one| (one.name.as_str(), one.phase.as_ref()))
        .collect();
    names
        .into_iter()
        .map(|name| {
            let phase = phases.get(name).copied().flatten();
            phase.map_or_else(|| name.to_owned(), |phase| format!("{name} (at {phase})"))
        })
        .collect()
}

/// A campaign with no ledger at all has never been cleared; one with ledgers has a sector that
/// moved on since the last clear.
pub fn never_cleared(campaign: &CampaignReport) -> bool {
    !campaign.objectives.iter().any(|one| one.ledgered)
}

/// Why a campaign report is not ok, in the order `check` explains it: one failure per campaign it
/// holds of, in the campaigns' order.
pub fn campaign_failures_of(campaigns: &[CampaignReport]) -> Vec<String> {
    type Reason = fn(&CampaignReport) -> Option<String>;
    let reasons: [Reason; 9] = [
        |one| {
            (!one.unparsed.is_empty())
                .then(|| format!("campaign {}: files it reads could not be parsed", one.id))
        },
        |one| {
            (!one.drift.is_empty())
                .then(|| format!("campaign {}: a file is in two sectors", one.id))
        },
        |one| {
            (!one.plan.unreceipted.is_empty()).then(|| {
                format!(
                    "campaign {}: a defined phase changed without a concession",
                    one.id
                )
            })
        },
        |one| {
            (!one.unmeasured.is_empty())
                .then(|| format!("campaign {}: a scalar objective measured no number", one.id))
        },
        |one| (!one.stale.is_empty()).then(|| "stale ledger entries".to_owned()),
        |one| (!one.arithmetic).then(|| "ledger arithmetic does not hold".to_owned()),
        |one| {
            one.missing_ledger.then(|| {
                if never_cleared(one) {
                    format!("campaign {} has no ledger", one.id)
                } else {
                    format!(
                        "campaign {}: {} entered a window no ledger has recorded",
                        one.id,
                        unrecorded_sectors_of(one).join(", ")
                    )
                }
            })
        },
        |one| {
            (!one.missing_ledger && !one.new.is_empty())
                .then(|| "unrecorded campaign growth".to_owned())
        },
        |one| {
            (one.complete && !one.missing_ledger && one.on_complete == "remove").then(|| {
                format!(
                    "campaign {} is complete and declared onComplete: remove",
                    one.id
                )
            })
        },
    ];
    reasons
        .iter()
        .flat_map(|reason| campaigns.iter().filter_map(reason))
        .collect()
}
