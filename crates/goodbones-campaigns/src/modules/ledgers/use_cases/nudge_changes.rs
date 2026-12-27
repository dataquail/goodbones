//! The nudge, `campaigns status --changed` (`nudge-changes.use-case.ts`): what a diff touches,
//! which campaign and phase each touched sector is in, and what would move it on. The thing the
//! rest of the family exists to serve. HEAD's ledgers are read through git, and a `--hotfix`
//! concedes what the diff grew, through the ledgers' repositories.

use std::cell::OnceCell;
use std::collections::HashSet;

use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths::{basename, dirname};
use goodbones_core::kernel::value::js_number;

use super::nudge_result::{
    Ahead, Ask, BeforeAfter, Direction, Entered, Held, JudgedPhase, Mode, Nudge, NudgeHoldout,
    NudgeHoldouts, NudgeMeasure, NudgeSentBack, NudgedNote, NudgedPhase, Prerequisite,
    SectorHoldout, SectorNudge, Unbirth, Verdict, Working,
};
use super::verb_failed::{VerbFailed, refuse_held};
use crate::kernel::stamps::sorted_unique;
use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::detectors::domain::compile::{
    CompiledCampaign, CompiledObjective, CompiledPerimeter,
};
use crate::modules::detectors::domain::evaluate::distance_to_target;
use crate::modules::ledgers::domain::base_side::{BaseCampaign, BaseSide};
use crate::modules::ledgers::domain::git::Diff;
use crate::modules::ledgers::domain::ledger::root::{Change, Ledger};
use crate::modules::ledgers::domain::ledger::root_ops::{Reconciliation, reconcile_entries};
use crate::modules::ledgers::domain::measure_ledger::root::MeasureLedger;
use crate::modules::ledgers::domain::ports::clients::{GitClient, LedgersAtClient};
use crate::modules::ledgers::domain::ports::repositories::{
    LedgerId, LedgerRepositories, ObjectiveLedger, StoreFailed,
};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;
use crate::modules::ledgers::domain::services::campaign_ledgers::{
    CampaignLedgers, HOLDOUT_CAP, ledger_key_of, phase_id_of,
};
use crate::modules::ledgers::domain::services::concession::{
    ConcessionReceipt, conceded_measures_of, send_back_of,
};
use crate::modules::phases::domain::campaign_state::{
    CampaignEvaluation, ObjectiveHit, SectorState,
};
use crate::modules::phases::domain::phases::{
    Residue, done_phase_of, grows_at, is_open_phase, ledgered_for, objectives_in_window,
    on_ahead_of, on_touch_of, shared_window, window_of,
};
use crate::modules::sectors::domain::sectors::{
    LEGACY_SECTOR, SECTOR_HOLDOUT, is_shared, parse_sector_marker, sector_of_deleted,
};

/// The escape: the growth is conceded, with a reason naming the hotfix.
#[derive(Debug, Clone, Copy)]
pub struct Hotfix<'h> {
    pub reason: &'h str,
    pub by: &'h str,
}

#[derive(Clone, Copy)]
pub struct NudgeInput<'n> {
    pub family: &'n CampaignPolicy,
    pub repositories: LedgerRepositories<'n>,
    pub git: &'n dyn GitClient,
    pub ledgers_at: &'n dyn LedgersAtClient,
    pub evaluations: &'n [CampaignEvaluation<'n>],
    pub diff: &'n Diff,
    /// The exact mode's "before"; `None` is the ledger mode.
    pub base: Option<&'n BaseSide>,
    /// The ledger mode's "before" for work done ahead of the plan: HEAD's tree, evaluated, since
    /// no ledger counts what a sector has not entered.
    pub head_tree: Option<&'n BaseSide>,
    pub hotfix: Option<Hotfix<'n>>,
    pub now: f64,
    pub collation: &'n Collation,
}

/// HEAD's ledgers for one campaign: what the ledger mode reads a working tree's own concessions
/// against, since the working tree's ledgers already carry them.
struct HeadSide<'n> {
    ledgers: CampaignLedgers,
    at: &'n dyn LedgersAtClient,
    commit: &'n str,
}

impl<'n> HeadSide<'n> {
    /// `None` when HEAD has none of the campaign's ledgers — never committed, or in the first
    /// layout — and so no answer. One absent there, unreadable or of the other kind is no answer
    /// for its objective.
    fn of(input: &NudgeInput<'n>, rule: &CompiledCampaign) -> Option<Self> {
        let commit = input.diff.against.as_str();
        let mut ledgers = CampaignLedgers::default();
        for objective in &rule.objectives {
            let id = LedgerId {
                campaign: &rule.id,
                objective: Some(&objective.id),
            };
            let key = ledger_key_of(&rule.id, &objective.id);
            match input.ledgers_at.ledger(commit, id) {
                Ok(Some(ObjectiveLedger::Measure(one))) if objective.measure.is_some() => {
                    ledgers.measure_ledgers.insert(key, one);
                }
                Ok(Some(ObjectiveLedger::Holdouts(one))) if objective.measure.is_none() => {
                    ledgers.ledgers.insert(key, one);
                }
                _ => {}
            }
        }
        let any = !ledgers.ledgers.is_empty() || !ledgers.measure_ledgers.is_empty();
        any.then_some(Self {
            ledgers,
            at: input.ledgers_at,
            commit,
        })
    }

    /// One absent at HEAD, or one that does not decode, is no answer for that sector alone.
    fn record(&self, rule: &CompiledCampaign, sector: &str) -> Option<SectorRecord> {
        let found = self.at.sector_record(self.commit, &rule.id, sector);
        found.ok().flatten()
    }
}

/// The concessions `now` holds and `then` does not.
fn fresh<'l, T: PartialEq>(now: &'l [T], then: &'l [T]) -> impl Iterator<Item = &'l T> {
    now.iter().filter(move |one| !then.contains(one))
}

/// The ledger mode: what the working tree conceded for a sector, against HEAD's ledgers.
fn head_concessions_of(
    ledgers: &CampaignLedgers,
    head: &CampaignLedgers,
    rule: &CompiledCampaign,
    name: &str,
) -> Vec<String> {
    let mut found = Vec::new();
    for objective in &rule.objectives {
        let id = &objective.id;
        if objective.measure.is_some() {
            let held = |side: &'_ CampaignLedgers| -> Vec<_> {
                let ledger = side.measure_ledger_of(rule, objective);
                ledger.map_or_else(Vec::new, |one| one.concessions.clone())
            };
            found.extend(
                fresh(&held(ledgers), &held(head))
                    .filter(|one| one.sector == name)
                    .map(|one| format!("{id}: {} → {}", js_number(one.from), js_number(one.to))),
            );
            continue;
        }
        let held = |side: &'_ CampaignLedgers| -> Vec<_> {
            let ledger = side.ledger_of(rule, objective);
            ledger.map_or_else(Vec::new, |one| one.concessions.clone())
        };
        for one in fresh(&held(ledgers), &held(head)).filter(|one| one.sector == name) {
            match &one.change {
                Change::Growth { holdouts, .. } => {
                    found.extend(holdouts.iter().map(|entry| format!("{id}: {entry}")));
                }
                Change::Rebaseline { from, to } => found.push(format!(
                    "{id}: re-baselined {} → {}",
                    js_number(*from),
                    js_number(*to)
                )),
            }
        }
    }
    found
}

/// On the shared files: every objective read over them, what it counts, the phase that names it
/// and the sectors standing at that phase.
fn prerequisites_of(evaluation: &CampaignEvaluation<'_>, counts: &Residue) -> Vec<Prerequisite> {
    let rule = evaluation.rule;
    rule.objectives
        .iter()
        .filter(|one| one.over_shared)
        .map(|one| {
            let at = window_of(rule, one).from;
            let waiting = evaluation.sectors.values().filter(|two| {
                at == Some(two.phase) && two.name != LEGACY_SECTOR && !is_shared(rule, &two.name)
            });
            Prerequisite {
                objective: one.id.clone(),
                count: counts.get(&one.id).copied().unwrap_or(0.0),
                phase: at.and_then(|at| phase_id_of(rule, at)),
                waiting: sorted_unique(waiting.map(|two| two.name.clone())),
            }
        })
        .collect()
}

/// The markers the diff deleted, with the sector each un-births: by the name the marker gave it,
/// else its folder's.
fn unbirths_of(input: &NudgeInput<'_>, rule: &CompiledCampaign) -> Vec<Unbirth> {
    let Some(CompiledPerimeter::Marker { marker, .. }) = &rule.perimeter else {
        return Vec::new();
    };
    let deleted = input.diff.deleted.iter();
    deleted
        .filter(|file| marker.iter().any(|one| one.test(file)))
        .map(|file| {
            let text = input.git.tree_at(&input.diff.against).read_text(file);
            let named = parse_sector_marker(&text.unwrap_or_default());
            Unbirth {
                campaign: rule.id.clone(),
                sector: named
                    .ok()
                    .flatten()
                    .and_then(|one| one.name)
                    .unwrap_or_else(|| basename(&dirname(file))),
                marker: file.clone(),
            }
        })
        .collect()
}

/// One campaign's side of the question.
struct Campaign<'n> {
    input: NudgeInput<'n>,
    evaluation: &'n CampaignEvaluation<'n>,
    rule: &'n CompiledCampaign,
    base: Option<&'n BaseCampaign>,
    /// Read from git once, and only when the diff touches a sector of this campaign.
    head: OnceCell<Option<HeadSide<'n>>>,
    in_window: Vec<&'n ObjectiveHit>,
}

/// One sector as it is judged.
struct Judged<'n> {
    name: &'n str,
    state: &'n SectorState,
    record: Option<&'n SectorRecord>,
    at: usize,
    shared: bool,
    /// The objectives in the judged window, as indices into the campaign's. A prerequisite is
    /// scored on the shared files, where it is ledgered: a sector that waits on one is not judged
    /// by it.
    dimensions: Vec<usize>,
}

/// What the dimensions say, before and after.
#[derive(Default)]
struct Scores {
    before: Residue,
    after: Residue,
    /// What a holdout dimension may stand at without having gone back: the count before, or what
    /// the head's ledger carries where a concession on this branch raised it.
    held: Residue,
    measures: Vec<NudgeMeasure>,
}

/// What the diff did to the holdouts.
#[derive(Default)]
struct Changes {
    added: Vec<String>,
    removed: Vec<String>,
    conceded: Vec<String>,
    edits_holdout: bool,
}

struct Judgement {
    ask: Ask,
    verdict: Verdict,
    held: Vec<Held>,
    /// The dimensions a scalar or a holdout went back in.
    direction: Direction,
}

fn size(n: usize) -> f64 {
    n as f64
}

fn count_in(counts: &Residue, id: &str) -> f64 {
    counts.get(id).copied().unwrap_or(0.0)
}

impl<'n> Campaign<'n> {
    fn of(input: NudgeInput<'n>, evaluation: &'n CampaignEvaluation<'n>) -> Self {
        Self {
            input,
            evaluation,
            rule: evaluation.rule,
            base: input.base.and_then(|one| one.campaign(&evaluation.rule.id)),
            head: OnceCell::new(),
            in_window: evaluation.hits_in_window(),
        }
    }

    fn ledgers(&self) -> &'n CampaignLedgers {
        &self.input.family.ledgers
    }

    fn head(&self) -> Option<&HeadSide<'n>> {
        self.head
            .get_or_init(|| {
                // In the exact mode too, for a campaign the base tree was not all read for.
                let is_judged_exactly = self
                    .input
                    .base
                    .is_some_and(|base| !base.held.iter().any(|one| one.id == self.rule.id));
                if is_judged_exactly {
                    None
                } else {
                    HeadSide::of(&self.input, self.rule)
                }
            })
            .as_ref()
    }

    fn objectives<'a>(&'a self, at: &'a [usize]) -> impl Iterator<Item = &'a CompiledObjective> {
        let all = &self.rule.objectives;
        at.iter().filter_map(|index| all.get(*index))
    }

    /// The sectors the diff touches. One finishes by deleting its files, so a diff that only
    /// deletes is touching the sector the files stood in. A file that a sector's end state requires
    /// is the sector's too, wherever it is, made, changed or gone.
    fn touched(&self) -> Vec<String> {
        let (index, diff) = (&self.evaluation.index, self.input.diff);
        let touched = diff.touched.keys().filter_map(|file| index.sector_of(file));
        let deleted = diff.deleted.iter();
        let required = diff
            .touched
            .keys()
            .chain(&diff.deleted)
            .filter_map(|file| self.evaluation.required.get(file))
            .flatten()
            .cloned();
        sorted_unique(
            touched
                .chain(deleted.filter_map(|file| sector_of_deleted(self.rule, index, file)))
                .chain(required),
        )
    }

    /// The phase the diff found the sector at, and what the working tree's concessions did to it.
    /// The base tree's, where it says one the plan still has; else the ledgers stand in: the
    /// working tree's carry its own concessions, so where HEAD's placed the sector is where the
    /// diff found it, when that is further on.
    fn judged_at(
        &self,
        name: &str,
        record: Option<&SectorRecord>,
    ) -> (usize, Option<NudgeSentBack>) {
        let rule = self.rule;
        let based = self.base.and_then(|base| base.sectors.get(name));
        let base_index = based.and_then(|sector| match &sector.phase {
            None => Some(done_phase_of(rule)),
            Some(id) => rule.phases.iter().position(|one| one.id == *id),
        });
        if let Some(index) = base_index {
            return (index, None);
        }
        let placed = self.ledgers().phase_of(rule, name);
        let (Some(head), Some(record)) = (self.head(), record) else {
            return (placed, None);
        };
        let before = head.record(rule, name);
        let placed_at_head = head.ledgers.phase_with(rule, name, before.as_ref(), &[]);
        if placed_at_head <= placed {
            return (placed, None);
        }
        let was_live = |phase: &str, at: &str| {
            before
                .iter()
                .flat_map(|one| &one.attested)
                .any(|one| one.phase == phase && one.at == at && one.revoked.is_none())
        };
        let revoked = record
            .attested
            .iter()
            .filter(|one| one.revoked.is_some() && was_live(&one.phase, &one.at))
            .map(|one| one.phase.clone())
            .collect();
        let sent = NudgeSentBack {
            from: phase_id_of(rule, placed_at_head),
            to: phase_id_of(rule, placed),
            revoked,
        };
        (placed_at_head, Some(sent))
    }

    /// A scalar's dimension: its distance to target from the value before, and whether the value
    /// now is worse than it may be.
    fn measure(&self, judged: &Judged<'_>, objective: &CompiledObjective) -> (f64, NudgeMeasure) {
        let Judged { name, state, .. } = *judged;
        let id = &objective.id;
        let ledger = self.ledgers().measure_ledger_of(self.rule, objective);
        let recorded = ledger
            .and_then(|one| one.sectors.get(name))
            .filter(|own| own.closed.is_none())
            .map(|own| own.recorded);
        let based = self
            .base
            .and_then(|base| base.sectors.get(name))
            .and_then(|sector| sector.values.get(id));
        let was = based.map_or(recorded, |value| *value);
        let now = state.values.get(id).copied().filter(|one| !one.is_nan());
        let past = |limit: f64| {
            now.is_none_or(|now| {
                MeasureLedger::bound_for(&objective.direction, limit, objective.tolerance)
                    .breaches(now)
            })
        };
        let rose = was.is_some_and(past);
        // A rise the head's ledger has receipted: conceded up to, so the sector is within what it
        // is held to.
        let conceded = rose && recorded.is_some_and(|recorded| !past(recorded));
        // A rise the judged phase expects: `clear` records it.
        let grows = rose && !conceded && (judged.shared || grows_at(self.rule, judged.at, id));
        let before = was.map_or_else(
            || count_in(&state.counts, id),
            |was| distance_to_target(objective, was),
        );
        let measure = NudgeMeasure {
            objective: id.clone(),
            direction: objective.direction.clone(),
            before: was,
            after: now,
            recorded,
            target: objective.target,
            tolerance: objective.tolerance,
            back: rose && !conceded && !grows,
            conceded,
            grows,
        };
        (before, measure)
    }

    fn scores(&self, judged: &Judged<'_>) -> Scores {
        let mut out = Scores::default();
        for objective in self.objectives(&judged.dimensions) {
            let id = objective.id.as_str();
            out.after.insert(id, count_in(&judged.state.counts, id));
            if objective.measure.is_some() {
                let (before, measure) = self.measure(judged, objective);
                out.before.insert(id, before);
                out.measures.push(measure);
                continue;
            }
            let ledger = self.ledgers().ledger_of(self.rule, objective);
            let carried = ledger
                .and_then(|one| one.sectors.get(judged.name))
                .map_or(0.0, |own| size(own.holdouts.len()));
            let before = self
                .base
                .map_or(carried, |base| base.count(judged.name, id).unwrap_or(0.0));
            out.before.insert(id, before);
            out.held.insert(id, before.max(carried));
        }
        out
    }

    /// How far, in lines, the diff is from a hit: `None` where the hit has no line, or the file
    /// no hunk.
    fn distance(&self, hit: &ObjectiveHit) -> Option<i64> {
        let range = hit.range?;
        let (start, end) = (range.start.line + 1, range.end.line + 1);
        self.input.diff.distance(&hit.violation.file, start, end)
    }

    /// What this diff added and removed, among the touched files.
    fn changes(&self, judged: &Judged<'_>) -> Changes {
        let (name, diff) = (judged.name, self.input.diff);
        let mut out = Changes::default();
        for objective in self.objectives(&judged.dimensions) {
            if objective.measure.is_some() {
                continue;
            }
            let id = &objective.id;
            let hits: Vec<&ObjectiveHit> = self
                .evaluation
                .hits
                .iter()
                .filter(|hit| hit.sector == name && hit.objective == *id)
                .collect();
            let entries: Vec<String> = hits.iter().map(|hit| hit.entry.clone()).collect();
            let ledger = self.ledgers().ledger_of(self.rule, objective);
            let reconciled = ledger.map(|one| one.reconcile(name, &entries, objective.unit));

            let (known, found) = if let Some(base) = self.base {
                // Against the base tree, reconciled as a ledger is — a holdout that drifted or was
                // renamed is the same one: what it did not have is new, unless the head's ledger
                // carries it, conceded on this branch.
                let known: Vec<String> = base
                    .hits
                    .iter()
                    .filter(|hit| hit.sector == name && hit.objective == *id)
                    .map(|hit| hit.entry.clone())
                    .collect();
                let unique: Vec<String> = {
                    let mut seen = HashSet::new();
                    known
                        .iter()
                        .filter(|one| seen.insert(one.as_str()))
                        .cloned()
                        .collect()
                };
                let against = reconcile_entries(&unique, &entries, objective.unit);
                let carried = reconciled.map_or_default(|one| one.ledgered);
                let (receipted, unrecorded): (Vec<String>, Vec<String>) = against
                    .unrecorded
                    .into_iter()
                    .partition(|entry| carried.contains(entry));
                out.conceded
                    .extend(receipted.iter().map(|entry| format!("{id}: {entry}")));
                let found = Reconciliation {
                    unrecorded,
                    ..against
                };
                (unique, found)
            } else {
                let known = ledger
                    .and_then(|one| one.sectors.get(name))
                    .map_or_else(Vec::new, |own| own.holdouts.clone());
                let found = reconciled.unwrap_or_else(|| Reconciliation {
                    unrecorded: entries.clone(),
                    ..Reconciliation::default()
                });
                (known, found)
            };

            for entry in &found.unrecorded {
                let hit = hits.iter().find(|one| one.entry == *entry);
                // One on a file that the diff deleted is on the file that requires it, and one on
                // what a file says may be new by another that asks.
                let made = |hit: &&ObjectiveHit| {
                    let subject = hit.violation.subject.as_ref();
                    diff.touches(&hit.violation.file)
                        || hit.asker.as_ref().is_some_and(|one| diff.touches(one))
                        || subject.is_some_and(|one| diff.deleted.contains(one))
                };
                if hit.is_some_and(made) {
                    out.added.push(format!("{id}: {entry}"));
                }
            }
            let stale = found.stale.iter();
            out.removed
                .extend(stale.map(|entry| format!("{id}: {entry}")));
            let held: HashSet<&String> = known.iter().chain(&found.ledgered).collect();
            out.edits_holdout |= !found.stale.is_empty()
                || hits
                    .iter()
                    .any(|hit| held.contains(&hit.entry) && self.distance(hit) == Some(0));
        }
        out
    }

    /// What the working tree's ledgers carry for a sector and HEAD's do not, whether or not a
    /// concession says so: a holdout that is there, or a recorded value that is worse.
    fn unsaid_growth(&self, judged: &Judged<'_>, head: &CampaignLedgers) -> Vec<String> {
        let (rule, name) = (self.rule, judged.name);
        let mut found = Vec::new();
        for objective in self.objectives(&judged.dimensions) {
            let id = &objective.id;
            if objective.measure.is_some() {
                let recorded = |side: &CampaignLedgers| {
                    let ledger = side.measure_ledger_of(rule, objective)?;
                    ledger.sectors.get(name).map(|own| own.recorded)
                };
                if let (Some(was), Some(now)) = (recorded(head), recorded(self.ledgers()))
                    && MeasureLedger::bound_for(&objective.direction, was, 0.0).breaches(now)
                {
                    found.push(format!("{id}: {} → {}", js_number(was), js_number(now)));
                }
                continue;
            }
            let hits = self.evaluation.hits.iter();
            let entries: Vec<String> = hits
                .filter(|hit| hit.sector == name && hit.objective == *id)
                .map(|hit| hit.entry.clone())
                .collect();
            let Some(ledger) = self.ledgers().ledger_of(rule, objective) else {
                continue;
            };
            let carried = ledger.reconcile(name, &entries, objective.unit).ledgered;
            let new = head.ledger_of(rule, objective).map_or_else(
                || carried.clone(),
                |one| one.reconcile(name, &carried, objective.unit).unrecorded,
            );
            found.extend(new.iter().map(|entry| format!("{id}: {entry}")));
        }
        found
    }

    /// One judgement, and the verdict and the direction are both read off it. A holdout dimension
    /// goes back by any rise past what it is held to; a scalar by its tolerance, where no record
    /// covers the rise. Only the holdouts are paid down: a scalar has none to touch.
    fn judge(&self, judged: &Judged<'_>, scores: &Scores, edits_holdout: bool) -> Judgement {
        let rule = self.rule;
        let Scores {
            before,
            after,
            held,
            measures,
        } = scores;
        let holdouts = held
            .iter()
            .filter(|(id, held)| count_in(after, id) > **held)
            .map(|(id, _)| id.to_owned());
        let scalars = measures.iter().filter(|one| one.back);
        let back = sorted_unique(holdouts.chain(scalars.map(|one| one.objective.clone())));
        let improved = |one: &NudgeMeasure| match (one.before, one.after) {
            (Some(from), Some(to)) if one.direction == "down" => to < from,
            (Some(from), Some(to)) => to > from,
            _ => false,
        };
        let better = held
            .keys()
            .any(|id| count_in(after, id) < count_in(before, id))
            || measures.iter().any(improved);
        let total = |counts: &Residue| held.keys().fold(0.0, |sum, id| sum + count_in(counts, id));

        let on_touch = self.on_touch(judged);
        let open = rule.phases.get(judged.at).is_some_and(is_open_phase);
        // At an open phase the windows still open are earlier phases': each dimension that went
        // back is held by the phase that named it, so the last phase is no gap in the ratchet. One
        // no phase names is held by the open phase's own word.
        let mut held_by = Vec::new();
        if open && !judged.shared {
            for id in &back {
                let Some(objective) = rule.objectives.iter().find(|one| one.id == *id) else {
                    continue;
                };
                let from = window_of(rule, objective).from;
                let owed = from.map_or(on_touch, |from| on_touch_of(rule, from));
                if owed != "advise" {
                    held_by.push(Held {
                        objective: id.clone(),
                        phase: from.and_then(|from| phase_id_of(rule, from)),
                        on_touch: owed.to_owned(),
                    });
                }
            }
        }
        let went_back = |back: bool| if back { Verdict::Back } else { Verdict::Ok };
        let (ask, verdict) = if open {
            (Ask::Note, went_back(!held_by.is_empty()))
        } else {
            match on_touch {
                "advise" => (Ask::None, Verdict::Ok),
                "ratchet" => (Ask::Hold, went_back(!back.is_empty())),
                _ => (
                    if edits_holdout {
                        Ask::PaydownRequired
                    } else {
                        Ask::PaydownOptional
                    },
                    if !back.is_empty() {
                        Verdict::Back
                    } else if edits_holdout && total(after) >= total(before) {
                        Verdict::NoPaydown
                    } else {
                        Verdict::Ok
                    },
                ),
            }
        };
        Judgement {
            ask,
            verdict,
            held: held_by,
            direction: Direction::of(better, !back.is_empty()),
        }
    }

    /// The shared files are advised, always: they are where the campaign builds what it will later
    /// take away, and `check` still holds their holdouts.
    fn on_touch(&self, judged: &Judged<'_>) -> &'n str {
        if judged.shared {
            "advise"
        } else {
            on_touch_of(self.rule, judged.at)
        }
    }

    /// Concedes what the diff grew. Like any concession, it may send the sector back: where every
    /// ledger it wrote places the sector, together — one record revoked once, whichever dimensions
    /// sent it back.
    fn concede(
        &self,
        judged: &Judged<'_>,
        measures: &[NudgeMeasure],
        hotfix: Hotfix<'_>,
    ) -> Result<Option<NudgeSentBack>, StoreFailed> {
        let (name, rule, repositories) = (judged.name, self.rule, self.input.repositories);
        let reason = format!("hotfix: {}", hotfix.reason);
        let receipt = ConcessionReceipt {
            at: self.input.now,
            by: hotfix.by,
            reason: &reason,
        };
        let mut written = Vec::new();
        for objective in self.objectives(&judged.dimensions) {
            let next = if objective.measure.is_some() {
                let back = |one: &NudgeMeasure| one.objective == objective.id && one.back;
                let ledger = self.ledgers().measure_ledger_of(rule, objective);
                let Some(ledger) = ledger.filter(|_| measures.iter().any(back)) else {
                    continue;
                };
                let ledger = ledger.clone();
                let done =
                    conceded_measures_of(ledger, self.evaluation, objective, Some(name), &receipt);
                if done.conceded.is_empty() {
                    continue;
                }
                ObjectiveLedger::Measure(done.ledger)
            } else {
                let Some(ledger) = self.ledgers().ledger_of(rule, objective) else {
                    continue;
                };
                let hits = self.evaluation.hits.iter();
                let entries: Vec<String> = hits
                    .filter(|hit| hit.sector == name && hit.objective == objective.id)
                    .map(|hit| hit.entry.clone())
                    .collect();
                let unrecorded = ledger.reconcile(name, &entries, objective.unit).unrecorded;
                if unrecorded.is_empty() {
                    continue;
                }
                let mut next: Ledger = ledger.clone();
                next.concede(name, &unrecorded, &receipt.for_holdouts());
                ObjectiveLedger::Holdouts(next)
            };
            repositories.ledgers.save(&next)?;
            written.push(next);
        }
        let (sent, records) = send_back_of(self.ledgers(), rule, &[name], &written, &receipt);
        for record in &records {
            repositories.sector_records.save(record)?;
        }
        Ok(sent.into_iter().next().map(|one| NudgeSentBack {
            from: one.from,
            to: one.to,
            revoked: one.revoked,
        }))
    }

    /// A holdout paid down of an objective whose phase lies past where the sector stands after the
    /// diff. Work done in order carries the sector into the phase it pays, so this is only work
    /// done out of it — what a missing attestation, or an earlier phase's residue, holds back. The
    /// legacy and the shared files stand on no rung to be ahead of, and a scalar has no holdout to
    /// pay.
    fn ahead(&self, judged: &Judged<'_>) -> Vec<Ahead> {
        let rule = self.rule;
        let of_head = || self.input.head_tree.and_then(|one| one.campaign(&rule.id));
        let before = self.base.or_else(of_head);
        let Some(before) = before.filter(|_| !judged.shared && judged.name != LEGACY_SECTOR) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (at, objective) in rule.objectives.iter().enumerate() {
            if objective.measure.is_some()
                || objective.over_shared
                || judged.dimensions.contains(&at)
            {
                continue;
            }
            let from = window_of(rule, objective).from;
            let Some(from) = from.filter(|from| *from > judged.state.phase) else {
                continue;
            };
            let Some(was) = before.count(judged.name, &objective.id) else {
                continue;
            };
            let now = count_in(&judged.state.counts, &objective.id);
            let owes = on_ahead_of(rule, judged.at, Some(objective));
            if now < was && owes != "ignore" {
                out.push(Ahead {
                    objective: objective.id.clone(),
                    phase: phase_id_of(rule, from),
                    before: was,
                    after: now,
                    on_ahead: owes.to_owned(),
                });
            }
        }
        out
    }

    /// The sector's holdouts in window, the nearest the change first.
    fn holdouts(&self, name: &str) -> NudgeHoldouts {
        let diff = self.input.diff;
        let own = || self.in_window.iter().filter(|hit| hit.sector == name);
        let whole = |hit: &&&ObjectiveHit| hit.entry == SECTOR_HOLDOUT;
        let mut near: Vec<(bool, i64, &ObjectiveHit)> = own()
            .filter(|hit| !whole(hit) && diff.touches(&hit.violation.file))
            .map(|hit| {
                let distance = self.distance(hit).unwrap_or(i64::MAX);
                (hit.range.is_none(), distance, *hit)
            })
            .collect();
        near.sort_by(|left, right| {
            (left.0, left.1)
                .cmp(&(right.0, right.1))
                .then_with(|| self.input.collation.compare(&left.2.entry, &right.2.entry))
        });
        NudgeHoldouts {
            total: own().count(),
            touched: near.len(),
            cap: HOLDOUT_CAP,
            shown: near
                .iter()
                .take(HOLDOUT_CAP)
                .map(|(_, _, hit)| NudgeHoldout {
                    required: hit.asker.as_ref().map(|_| hit.entry.clone()),
                    file: hit.violation.file.clone(),
                    subject: hit.violation.subject.clone(),
                    objective: hit.objective.clone(),
                    line: hit.range.map(|range| range.start.line + 1),
                    message: hit.violation.message.clone(),
                })
                .collect(),
            sector: own()
                .filter(whole)
                .map(|hit| SectorHoldout {
                    objective: hit.objective.clone(),
                    message: hit.violation.message.clone(),
                })
                .collect(),
        }
    }

    /// The objectives the sector is working toward, in phase order; for a campaign with no phases,
    /// every one in window with residue.
    fn working(&self, state: &SectorState, toward: &Residue) -> Vec<Working> {
        let rule = self.rule;
        let working: Vec<&CompiledObjective> = if rule.phases.is_empty() {
            self.objectives(&state.in_window)
                .filter(|one| count_in(&state.counts, &one.id) > 0.0)
                .collect()
        } else {
            let phase = rule.phases.get(state.phase);
            phase
                .into_iter()
                .flat_map(|one| &one.objectives)
                .filter(|id| toward.contains_key(id))
                .filter_map(|id| rule.objectives.iter().find(|one| one.id == *id))
                .collect()
        };
        working
            .into_iter()
            .map(|one| Working {
                id: one.id.clone(),
                intent: one.intent.clone(),
                shared: one.over_shared,
            })
            .collect()
    }

    fn sector(&self, name: &str) -> Result<Option<SectorNudge>, StoreFailed> {
        let rule = self.rule;
        let Some(state) = self.evaluation.sectors.get(name) else {
            return Ok(None);
        };
        let record = self.ledgers().record_of(rule, name);
        let (at, mut sent_back) = self.judged_at(name, record);
        let shared = is_shared(rule, name);
        let judged = Judged {
            name,
            state,
            record,
            at,
            shared,
            dimensions: if shared {
                shared_window(rule)
            } else {
                let mut within = objectives_in_window(rule, at, &state.position);
                within.retain(|one| {
                    rule.objectives
                        .get(*one)
                        .is_some_and(|one| !one.over_shared)
                });
                within
            },
        };
        self.nudge(&judged, &mut sent_back).map(Some)
    }

    fn nudge(
        &self,
        judged: &Judged<'_>,
        sent_back: &mut Option<NudgeSentBack>,
    ) -> Result<SectorNudge, StoreFailed> {
        let (rule, name, state) = (self.rule, judged.name, judged.state);
        let scores = self.scores(judged);
        let mut changes = self.changes(judged);
        // The ledger mode: what the working tree conceded for the sector. Its own ledgers already
        // carry it, so it is neither added nor back — and it is the one thing a reviewer must see.
        if let Some(head) = self.head().filter(|_| self.base.is_none()) {
            let own = head_concessions_of(self.ledgers(), &head.ledgers, rule, name);
            changes.conceded.extend(own);
            // Where a base tree was asked for and not all read, it cannot say what the diff wrote
            // into a ledger with no concession. HEAD's ledgers can.
            if self.input.base.is_some() {
                let unsaid = self.unsaid_growth(judged, &head.ledgers);
                changes.conceded.extend(unsaid);
                changes.conceded = sorted_unique(std::mem::take(&mut changes.conceded));
            }
        }
        let Judgement {
            ask,
            mut verdict,
            held,
            direction,
        } = self.judge(judged, &scores, changes.edits_holdout);
        if let Some(hotfix) = self.input.hotfix.filter(|_| verdict != Verdict::Ok) {
            if let Some(moved) = self.concede(judged, &scores.measures, hotfix)? {
                *sent_back = Some(moved);
            }
            verdict = Verdict::Hotfix;
        }
        let ahead = self.ahead(judged);
        if verdict == Verdict::Ok && ahead.iter().any(|one| one.on_ahead == "ratchet") {
            verdict = Verdict::Ahead;
        }

        let phase = rule.phases.get(state.phase);
        let phase_id = phase_id_of(rule, state.phase);
        let entered = state
            .in_window
            .iter()
            .filter(|one| !judged.dimensions.contains(one))
            .filter_map(|one| rule.objectives.get(*one))
            .filter(|one| ledgered_for(rule, one, name));
        let belongs = |file: &&String| {
            self.evaluation.index.sector_of(file).as_deref() == Some(LEGACY_SECTOR)
        };
        let toward = state.toward_next(rule);
        let sorted = |mut entries: Vec<String>| {
            entries.sort_by(|left, right| {
                goodbones_core::kernel::ordering::compare_utf16(left, right)
            });
            entries
        };
        Ok(SectorNudge {
            campaign: rule.id.clone(),
            sector: name.to_owned(),
            phase: NudgedPhase {
                index: state.phase,
                of: rule.phases.len(),
                open: phase.is_some_and(is_open_phase),
                attested: phase.is_some_and(|one| one.attested),
                since: judged.record.map(|one| one.since.clone()),
                id: phase_id.clone(),
            },
            judged: JudgedPhase {
                id: phase_id_of(rule, judged.at),
                index: judged.at,
            },
            intent: phase.and_then(|one| one.intent.clone()),
            objectives: self.working(state, &toward),
            shared: judged.shared,
            prerequisites: if judged.shared {
                prerequisites_of(self.evaluation, &state.counts)
            } else {
                Vec::new()
            },
            notes: judged
                .record
                .into_iter()
                .flat_map(|one| &one.notes)
                .filter(|one| one.phase == phase_id)
                .map(|one| NudgedNote {
                    at: one.at.clone(),
                    by: one.by.clone(),
                    text: one.text.clone(),
                })
                .collect(),
            on_touch: self.on_touch(judged).to_owned(),
            ask,
            verdict,
            held,
            residue: BeforeAfter {
                before: scores.before,
                after: scores.after,
            },
            direction,
            toward,
            holdouts: self.holdouts(name),
            added: sorted(changes.added),
            removed: sorted(changes.removed),
            conceded: sorted(changes.conceded),
            ahead,
            on_ahead: on_ahead_of(rule, judged.at, None).to_owned(),
            sent_back: sent_back.take(),
            entered: entered
                .map(|one| Entered {
                    objective: one.id.clone(),
                    count: count_in(&state.counts, &one.id),
                })
                .collect(),
            measures: scores.measures,
            belongs_in_sector: if name == LEGACY_SECTOR {
                self.input
                    .diff
                    .added
                    .iter()
                    .filter(belongs)
                    .cloned()
                    .collect()
            } else {
                Vec::new()
            },
            unmatched_owns: state.sector.unmatched_owns.clone().unwrap_or_default(),
        })
    }
}

/// The nudge for one diff. The "before" side is the ledger, or the base tree evaluated whole in
/// the exact mode; the "after" side is the tree now. A sector is judged by the phase it stood at
/// before the diff: entering a later phase's window is what the campaign asks for, so what that
/// window counts for the first time is listed as entered, and neither it nor the later phase's
/// `onTouch` is held against the diff that got the sector there. A campaign held by files that were
/// not parsed has no "after", and fails the whole nudge.
pub fn nudge_changes_use_case(input: NudgeInput<'_>) -> Result<Nudge, VerbFailed> {
    input.evaluations.iter().try_for_each(refuse_held)?;
    let (mut sectors, mut unbirths) = (Vec::new(), Vec::new());
    for evaluation in input.evaluations {
        unbirths.extend(unbirths_of(&input, evaluation.rule));
        let campaign = Campaign::of(input, evaluation);
        for name in campaign.touched() {
            sectors.extend(campaign.sector(&name)?);
        }
    }
    Ok(Nudge {
        version: 1,
        mode: if input.base.is_some() {
            Mode::Exact
        } else {
            Mode::Ledger
        },
        base: input.diff.base.clone(),
        touched: sorted_unique(input.diff.touched.keys().cloned()),
        ok: sectors.iter().all(|one| one.verdict.passes()),
        sectors,
        unbirths,
        tests_checked: "unknown",
    })
}
