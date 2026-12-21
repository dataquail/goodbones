//! What `clear` records of a campaign's phases, and what changed since (`plan.root-ops.ts`).

use std::collections::HashSet;

use goodbones_core::kernel::value::Value;
use serde::Serialize;

use super::root::{PlanPhase, PlanRecord, PlanVersion};
use crate::kernel::digest::digest;
use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::manifest::domain::rules::PhaseRule;

#[expect(
    clippy::cast_precision_loss,
    reason = "a phase's concession count as the plan's JavaScript number, far below 2^53"
)]
fn receipts_of(phase: &PhaseRule) -> f64 {
    phase.concessions.len() as f64
}

/// `planOf`.
pub fn plan_of(rule: &CompiledCampaign) -> PlanRecord {
    PlanRecord {
        version: PlanVersion::Two,
        campaign: rule.id.clone(),
        phases: rule
            .phases
            .iter()
            .map(|phase| PlanPhase {
                id: phase.id.clone(),
                hash: phase.hash.clone(),
                defined: phase.is_defined(),
                concessions: receipts_of(phase),
            })
            .collect(),
    }
}

/// `PlanDiff`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PlanDiff {
    /// Open phases that gained criteria, and phases that are new: free.
    pub refined: Vec<String>,
    /// Defined phases whose definition changed, or that were removed.
    pub changed: Vec<String>,
    /// Changed phases with no new concession — what fails `check`.
    pub unreceipted: Vec<String>,
}

/// What a version 1 plan recorded for a phase standing at `index`: the digest of its definition
/// with the index in it.
#[expect(
    clippy::cast_precision_loss,
    reason = "a version 1 plan hashed the phase's index as a JavaScript number"
)]
fn placed_hash_of(phase: &PhaseRule, index: usize) -> String {
    let Value::Object(definition) = &phase.definition else {
        return phase.hash.clone();
    };
    let mut placed = definition.clone();
    placed.insert("index", Value::Number(index as f64));
    digest(&Value::Object(placed))
}

/// The longest run of ids two orders agree on; what is outside it moved.
fn kept_in_order<'i>(before: &[&'i str], after: &[&'i str]) -> HashSet<&'i str> {
    // `lengths[i][j]`: the longest run of `before[i..]` and `after[j..]`.
    let mut lengths = vec![vec![0_usize; after.len() + 1]; before.len() + 1];
    let at = |lengths: &[Vec<usize>], i: usize, j: usize| -> usize {
        lengths
            .get(i)
            .and_then(|row| row.get(j))
            .copied()
            .unwrap_or(0)
    };
    for (i, left) in before.iter().enumerate().rev() {
        for (j, right) in after.iter().enumerate().rev() {
            let length = if left == right {
                at(&lengths, i + 1, j + 1) + 1
            } else {
                at(&lengths, i + 1, j).max(at(&lengths, i, j + 1))
            };
            if let Some(slot) = lengths.get_mut(i).and_then(|row| row.get_mut(j)) {
                *slot = length;
            }
        }
    }
    let mut kept = HashSet::new();
    let (mut i, mut j) = (0, 0);
    while let (Some(left), Some(right)) = (before.get(i), after.get(j)) {
        if left == right {
            kept.insert(*left);
            i += 1;
            j += 1;
        } else if at(&lengths, i + 1, j) >= at(&lengths, i, j + 1) {
            i += 1;
        } else {
            j += 1;
        }
    }
    kept
}

/// `planDiffOf`.
pub fn plan_diff_of(rule: &CompiledCampaign, recorded: Option<&PlanRecord>) -> PlanDiff {
    let mut diff = PlanDiff::default();
    let Some(recorded) = recorded else {
        return diff;
    };
    // The phases both plans have, in each one's order: what stands outside their longest common
    // run moved relative to the rest.
    let before: Vec<&str> = recorded
        .phases
        .iter()
        .map(|one| one.id.as_str())
        .filter(|id| rule.phases.iter().any(|one| one.id == *id))
        .collect();
    let after: Vec<&str> = rule
        .phases
        .iter()
        .map(|one| one.id.as_str())
        .filter(|id| recorded.phases.iter().any(|one| one.id == *id))
        .collect();
    let stayed = kept_in_order(&before, &after);

    for phase in &rule.phases {
        let Some((index, before)) = recorded
            .phases
            .iter()
            .enumerate()
            .find(|(_, one)| one.id == phase.id)
        else {
            diff.refined.push(phase.id.clone());
            continue;
        };
        let asked = match recorded.version {
            PlanVersion::One => placed_hash_of(phase, index) == before.hash,
            PlanVersion::Two => phase.hash == before.hash,
        };
        if asked && stayed.contains(phase.id.as_str()) {
            continue;
        }
        if !before.defined {
            // An open phase is last wherever it is; only what it asks can change.
            if !asked {
                diff.refined.push(phase.id.clone());
            }
            continue;
        }
        diff.changed.push(phase.id.clone());
        if receipts_of(phase) <= before.concessions {
            diff.unreceipted.push(phase.id.clone());
        }
    }
    for before in &recorded.phases {
        if before.defined && !rule.phases.iter().any(|phase| phase.id == before.id) {
            diff.changed.push(before.id.clone());
            diff.unreceipted.push(before.id.clone());
        }
    }
    diff
}
