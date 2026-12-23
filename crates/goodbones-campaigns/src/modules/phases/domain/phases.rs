//! A phase is a named, ordered group of objectives (`core/phases.ts`): defined when it names one
//! or is attested, open when it has only an intent — and then it is last. A sector's phase is
//! derived, never declared: the first phase, in order, with residue for that sector. What
//! derivation cannot say is where a sector has been, and windows need that, so the per-sector
//! record keeps the furthest phase ever reached.

use std::collections::HashSet;

use crate::kernel::record::Record;
use crate::modules::detectors::domain::compile::{CompiledCampaign, CompiledObjective};
use crate::modules::manifest::domain::rules::PhaseRule;
use crate::modules::sectors::domain::sectors::is_shared;

/// The index a sector past every phase stands at.
pub fn done_phase_of(rule: &CompiledCampaign) -> usize {
    rule.phases.len()
}

/// The phase the legacy stands at, and a sector no `clear` has placed: the first. (With no
/// phases, the first is also the last.)
pub const LEGACY_PHASE: usize = 0;

pub fn is_open_phase(phase: &PhaseRule) -> bool {
    !phase.is_defined()
}

/// What the sector's own record says about its position: the furthest phase derived for it so far
/// (`None` before any `clear`, or when the phase it names is gone), and the phases attested.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SectorPosition {
    pub reached: Option<usize>,
    pub attested: HashSet<String>,
}

/// What a sector's record says of where it stands, as the phase logic reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordedPosition {
    pub reached: Option<String>,
    /// The phases attested and not revoked.
    pub attested: Vec<String>,
}

/// `positionOfRecord`.
pub fn position_of_record(
    rule: &CompiledCampaign,
    record: Option<&RecordedPosition>,
) -> SectorPosition {
    let Some(record) = record else {
        return SectorPosition::default();
    };
    SectorPosition {
        reached: record
            .reached
            .as_ref()
            .and_then(|id| rule.phases.iter().position(|phase| phase.id == *id)),
        attested: record.attested.iter().cloned().collect(),
    }
}

/// When an objective counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    /// The phase naming the objective; `None` for one no phase names, which is in window
    /// everywhere, the legacy included.
    pub from: Option<usize>,
    /// Exclusive; `None` to the end.
    pub until: Option<usize>,
}

pub fn window_of(rule: &CompiledCampaign, objective: &CompiledObjective) -> Window {
    Window {
        from: rule
            .phases
            .iter()
            .position(|phase| phase.objectives.contains(&objective.id)),
        until: objective
            .until
            .as_ref()
            .and_then(|until| rule.phases.iter().position(|phase| phase.id == *until)),
    }
}

/// A window a sector has passed never reopens for it: when a later plan edit sends the sector
/// back down the ladder, the transitional shapes it has already been through are not demanded
/// again.
pub fn is_shut(
    rule: &CompiledCampaign,
    objective: &CompiledObjective,
    position: &SectorPosition,
) -> bool {
    match (window_of(rule, objective).until, position.reached) {
        (Some(until), Some(reached)) => until <= reached,
        _ => false,
    }
}

/// An objective read over the shared files counts for a sector only through the phase that names
/// it — a prerequisite. One no phase names is the shared files' own, and in no sector's window.
pub fn in_window(
    rule: &CompiledCampaign,
    objective: &CompiledObjective,
    phase: usize,
    position: &SectorPosition,
) -> bool {
    if is_shut(rule, objective, position) {
        return false;
    }
    let Window { from, until } = window_of(rule, objective);
    if objective.over_shared && from.is_none() {
        return false;
    }
    from.is_none_or(|from| phase >= from) && until.is_none_or(|until| phase < until)
}

/// Whether a sector stands behind an objective's window — at a phase before the one naming it,
/// the window not shut. What a ledger carries there is work still owed, held until the sector
/// comes back, and neither stale nor closed.
pub fn is_behind(
    rule: &CompiledCampaign,
    objective: &CompiledObjective,
    phase: usize,
    position: &SectorPosition,
) -> bool {
    !is_shut(rule, objective, position)
        && window_of(rule, objective)
            .from
            .is_some_and(|from| from > phase)
}

/// Whether an objective is ledgered for a sector at all. One read over the shared files is
/// ledgered under them alone, however many sectors wait on it.
pub fn ledgered_for(rule: &CompiledCampaign, objective: &CompiledObjective, sector: &str) -> bool {
    !objective.over_shared || is_shared(rule, sector)
}

/// What counts on the shared files, which stand on no phase: every objective read over them, and
/// every scalar no phase names. As indices into the campaign's objectives.
pub fn shared_window(rule: &CompiledCampaign) -> Vec<usize> {
    selected(rule, |objective| {
        objective.over_shared
            || (objective.measure.is_some() && window_of(rule, objective).from.is_none())
    })
}

/// The objectives in window for a sector, as indices into the campaign's.
pub fn objectives_in_window(
    rule: &CompiledCampaign,
    phase: usize,
    position: &SectorPosition,
) -> Vec<usize> {
    selected(rule, |objective| {
        in_window(rule, objective, phase, position)
    })
}

fn selected(rule: &CompiledCampaign, keep: impl Fn(&CompiledObjective) -> bool) -> Vec<usize> {
    rule.objectives
        .iter()
        .enumerate()
        .filter(|(_, objective)| keep(objective))
        .map(|(index, _)| index)
        .collect()
}

/// The first phase, in order, with residue for the sector: an objective it names with a holdout
/// in the sector (and a window not shut), an attested phase not yet attested for it, or the open
/// phase, which always has residue. A sector past the last phase is done.
pub fn derive_phase(
    rule: &CompiledCampaign,
    count_of: impl Fn(&str) -> f64,
    position: &SectorPosition,
) -> usize {
    rule.phases
        .iter()
        .position(|phase| {
            is_open_phase(phase)
                || (phase.attested && !position.attested.contains(&phase.id))
                || phase.objectives.iter().any(|id| {
                    rule.objectives.iter().any(|one| {
                        one.id == *id && !is_shut(rule, one, position) && count_of(id) > 0.0
                    })
                })
        })
        .unwrap_or_else(|| done_phase_of(rule))
}

/// How many steps the ladder has: its defined phases.
pub fn steps_of(rule: &CompiledCampaign) -> usize {
    rule.phases
        .iter()
        .filter(|phase| phase.is_defined())
        .count()
}

/// Where a sector stands on the ladder, as a number: the phases behind it, plus the share of the
/// phase it stands in that is paid — the mean of its objectives' shares, `0` at an attested
/// phase, which nothing counts down.
pub fn ladder_position_of(
    rule: &CompiledCampaign,
    phase: usize,
    share_of: impl Fn(&str) -> f64,
) -> f64 {
    let steps = steps_of(rule);
    let at = match rule.phases.get(phase) {
        Some(at) if phase < steps => at,
        _ => return steps as f64,
    };
    if at.objectives.is_empty() {
        return phase as f64;
    }
    let sum = at.objectives.iter().fold(0.0, |sum, id| sum + share_of(id));
    let paid = sum / at.objectives.len() as f64;
    phase as f64 + paid.clamp(0.0, 1.0)
}

/// What a touched sector owes: the phase's own word, else the campaign's, else `advise` for an
/// open phase and `ratchet` for a defined one.
pub fn on_touch_of(rule: &CompiledCampaign, phase: usize) -> &str {
    let at = rule.phases.get(phase);
    at.and_then(|one| one.on_touch.as_deref())
        .or(rule.on_touch.as_deref())
        .unwrap_or(if at.is_some_and(is_open_phase) {
            "advise"
        } else {
            "ratchet"
        })
}

/// What a sector owes for work done ahead of the plan: the objective's own word, else the phase's,
/// else the campaign's, else `advise`.
pub fn on_ahead_of<'r>(
    rule: &'r CompiledCampaign,
    phase: usize,
    objective: Option<&'r CompiledObjective>,
) -> &'r str {
    objective
        .and_then(|one| one.on_ahead.as_deref())
        .or_else(|| rule.phases.get(phase)?.on_ahead.as_deref())
        .or(rule.on_ahead.as_deref())
        .unwrap_or("advise")
}

/// Whether a phase expects a scalar objective to rise: `grows` on the phase. For a sector
/// standing there a rise is recorded, not refused.
pub fn grows_at(rule: &CompiledCampaign, phase: usize, objective: &str) -> bool {
    rule.phases
        .get(phase)
        .and_then(|one| one.grows.as_ref())
        .is_some_and(|grows| grows.iter().any(|one| one == objective))
}

/// The residue vector: one dimension per objective in window, never summed.
pub type Residue = Record<f64>;

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::value::Value;

    use super::*;
    use crate::modules::detectors::domain::compile::compile_campaign;
    use crate::modules::manifest::domain::rules::{
        CampaignRule, Measure, MeasureSource, ObjectiveRule, Probes, SectorTerm,
    };

    fn objective(id: &str, until: Option<&str>, over: Option<&str>) -> ObjectiveRule {
        ObjectiveRule {
            name: format!("campaign/c/{id}"),
            id: id.to_owned(),
            campaign: "c".to_owned(),
            message: "m".to_owned(),
            intent: None,
            holdout: Some("sector".to_owned()),
            detect: None,
            sector: Some(SectorTerm::OneRoot),
            measure: None,
            direction: None,
            tolerance: None,
            target: None,
            end_state: None,
            until: until.map(ToOwned::to_owned),
            over: over.map(ToOwned::to_owned),
            on_ahead: None,
            probes: Probes::default(),
        }
    }

    fn phase(id: &str, objectives: &[&str], attested: bool) -> PhaseRule {
        PhaseRule {
            id: id.to_owned(),
            intent: None,
            objectives: objectives.iter().map(|one| (*one).to_owned()).collect(),
            attested,
            on_touch: None,
            on_ahead: None,
            grows: None,
            end_state: None,
            concessions: Vec::new(),
            definition: Value::Null,
            hash: id.to_owned(),
        }
    }

    fn campaign(phases: Vec<PhaseRule>, objectives: Vec<ObjectiveRule>) -> CompiledCampaign {
        compile_campaign(&CampaignRule {
            name: "campaign/c".to_owned(),
            id: "c".to_owned(),
            title: None,
            why: None,
            owner: None,
            scope: vec!["^src/".to_owned()],
            extensions: Vec::new(),
            legacy: None,
            shared: Some(vec!["^src/platform/".to_owned()]),
            perimeter: None,
            on_touch: None,
            on_ahead: None,
            phases,
            objectives,
            stale_after: None,
            on_complete: "keep".to_owned(),
        })
        .unwrap()
    }

    /// domain, repository, dual-write (a window), backfilled (attested), cutover, aggregates
    /// (open).
    fn billing() -> CompiledCampaign {
        campaign(
            vec![
                phase("domain", &["no-io"], false),
                phase("repository", &["no-raw-queries"], false),
                phase("dual-write", &["has-flag"], false),
                phase("backfilled", &[], true),
                phase("cutover", &["no-flag"], false),
                phase("aggregates", &[], false),
            ],
            vec![
                objective("no-io", None, None),
                objective("no-raw-queries", None, None),
                objective("has-flag", Some("cutover"), None),
                objective("no-flag", None, None),
                objective("legacy-lines", None, None),
            ],
        )
    }

    fn find<'r>(rule: &'r CompiledCampaign, id: &str) -> &'r CompiledObjective {
        rule.objectives.iter().find(|one| one.id == id).unwrap()
    }

    fn at(reached: Option<usize>, attested: &[&str]) -> SectorPosition {
        SectorPosition {
            reached,
            attested: attested.iter().map(|one| (*one).to_owned()).collect(),
        }
    }

    fn ids(rule: &CompiledCampaign, found: Vec<usize>) -> Vec<&str> {
        found
            .into_iter()
            .map(|one| rule.objectives[one].id.as_str())
            .collect()
    }

    #[test]
    fn a_window_runs_from_the_phase_naming_it_to_until_and_never_reopens() {
        let rule = billing();
        let window = |id| {
            let found = window_of(&rule, find(&rule, id));
            (found.from, found.until)
        };
        assert_eq!(window("no-io"), (Some(0), None));
        assert_eq!(window("has-flag"), (Some(2), Some(4)));
        assert_eq!(window("legacy-lines"), (None, None));
        let flag = find(&rule, "has-flag");
        let open: Vec<usize> = (0..6)
            .filter(|phase| in_window(&rule, flag, *phase, &at(None, &[])))
            .collect();
        assert_eq!(open, [2, 3]);
        assert!(in_window(&rule, flag, 2, &at(Some(3), &[])));
        assert!(!in_window(&rule, flag, 2, &at(Some(4), &[])));
        let held = |phase| ids(&rule, objectives_in_window(&rule, phase, &at(None, &[])));
        assert_eq!(held(0), ["no-io", "legacy-lines"]);
        assert_eq!(
            held(4),
            ["no-io", "no-raw-queries", "no-flag", "legacy-lines"]
        );
    }

    #[test]
    fn a_sector_may_be_named_shared_where_no_files_are() {
        let mut rule = billing();
        assert!(is_shared(&rule, "shared") && !is_shared(&rule, "billing"));
        rule.shared = None;
        assert!(!is_shared(&rule, "shared"));
    }

    #[test]
    fn a_shared_objective_counts_for_a_sector_only_from_the_phase_naming_it() {
        let lines = ObjectiveRule {
            holdout: None,
            sector: None,
            measure: Some(Measure::Sum(MeasureSource::Lines)),
            ..objective("lines", None, None)
        };
        let rule = campaign(
            vec![
                phase("fenced", &["no-io"], false),
                phase("rebuilt", &["has-guard"], false),
            ],
            vec![
                objective("no-io", None, None),
                objective("has-guard", None, Some("shared")),
                objective("no-raw-sql", None, Some("shared")),
                lines,
            ],
        );
        let nowhere = at(None, &[]);
        assert_eq!(
            ids(&rule, shared_window(&rule)),
            ["has-guard", "no-raw-sql", "lines"]
        );
        let held = |phase| ids(&rule, objectives_in_window(&rule, phase, &nowhere));
        assert_eq!(held(0), ["no-io", "lines"]);
        assert_eq!(held(1), ["no-io", "has-guard", "lines"]);
        let waiting = |id: &str| if id == "has-guard" { 1.0 } else { 0.0 };
        assert_eq!(derive_phase(&rule, waiting, &nowhere), 1);
        assert_eq!(derive_phase(&rule, |_| 0.0, &nowhere), 2);
        assert_eq!(done_phase_of(&rule), 2);
        let guard = find(&rule, "has-guard");
        assert!(!ledgered_for(&rule, guard, "billing"));
        assert!(ledgered_for(&rule, guard, "shared"));
        assert!(ledgered_for(&rule, find(&rule, "no-io"), "billing"));
    }

    #[test]
    fn the_phase_is_the_first_with_a_holdout_an_unattested_step_or_no_criteria() {
        let rule = billing();
        let derived = |holdouts: &[&str], position: &SectorPosition| {
            let count = |id: &str| if holdouts.contains(&id) { 3.0 } else { 0.0 };
            derive_phase(&rule, count, position)
        };
        let fresh = at(None, &[]);
        let filled = at(None, &["backfilled"]);
        assert_eq!(derived(&["no-io", "no-raw-queries"], &fresh), 0);
        assert_eq!(derived(&["no-raw-queries"], &fresh), 1);
        assert_eq!(derived(&["has-flag"], &fresh), 2);
        assert_eq!(derived(&[], &fresh), 3);
        assert_eq!(derived(&["no-flag"], &filled), 4);
        // The open phase is always residue, and an objective no phase names never places.
        assert_eq!(derived(&[], &filled), 5);
        assert_eq!(derived(&["legacy-lines"], &filled), 5);
        // A sector that reached cutover and lost its flag is not sent back to dual-write.
        assert_eq!(derived(&["has-flag"], &at(Some(4), &["backfilled"])), 5);
    }

    #[test]
    fn a_sector_is_behind_a_window_ahead_of_it_that_is_not_shut() {
        let rule = billing();
        let fell_back = at(Some(4), &[]);
        let behind = |id, position: &SectorPosition| is_behind(&rule, find(&rule, id), 0, position);
        assert!(behind("no-raw-queries", &fell_back));
        assert!(!behind("no-io", &fell_back));
        assert!(!behind("has-flag", &fell_back));
        assert!(!behind("legacy-lines", &at(None, &[])));
    }

    #[test]
    fn what_a_sector_owes_is_said_by_the_nearest_word() {
        let mut rule = billing();
        assert_eq!(on_touch_of(&rule, 0), "ratchet");
        assert_eq!(on_touch_of(&rule, 5), "advise");
        assert_eq!(on_touch_of(&rule, 6), "ratchet");
        assert_eq!(on_ahead_of(&rule, 0, None), "advise");
        rule.on_touch = Some("paydown".to_owned());
        rule.on_ahead = Some("ratchet".to_owned());
        rule.phases[0].on_touch = Some("advise".to_owned());
        rule.phases[3].on_ahead = Some("advise".to_owned());
        assert_eq!(on_touch_of(&rule, 0), "advise");
        assert_eq!(on_touch_of(&rule, 5), "paydown");
        assert_eq!(on_ahead_of(&rule, 3, None), "advise");
        assert_eq!(on_ahead_of(&rule, 2, None), "ratchet");
        rule.objectives[0].on_ahead = Some("ignore".to_owned());
        assert_eq!(on_ahead_of(&rule, 3, rule.objectives.first()), "ignore");
        assert_eq!(on_ahead_of(&rule, 2, rule.objectives.get(1)), "ratchet");
    }

    #[test]
    fn a_position_is_the_phases_behind_and_the_share_paid_of_this_one() {
        let rule = billing();
        assert_eq!(steps_of(&rule), 5);
        for (phase, share, position) in [
            (1, 0.0, 1.0),
            (1, 0.5, 1.5),
            (1, 1.0, 2.0),
            // Nothing counts an attested phase down.
            (3, 1.0, 3.0),
            // At the open phase, and past the last, every step is taken.
            (5, 0.0, 5.0),
            (6, 0.0, 5.0),
            // It never leaves its own phase, whatever a share says.
            (0, 7.0, 1.0),
            (0, -1.0, 0.0),
        ] {
            let found = ladder_position_of(&rule, phase, |_| share);
            assert!((found - position).abs() < 1e-9, "{phase} {share}: {found}");
        }
    }
}
