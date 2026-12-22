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
#[expect(
    clippy::cast_precision_loss,
    reason = "phase counts and indices are small, and the ladder position is a JavaScript number in the published report"
)]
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
