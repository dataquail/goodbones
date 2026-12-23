//! What `clear` records of a campaign's phases, and what changed since (`plan.root-ops.ts`).

use std::collections::HashSet;

use goodbones_core::kernel::value::Value;
use serde::Serialize;

use super::root::{PlanPhase, PlanRecord, PlanVersion};
use crate::kernel::digest::digest;
use crate::modules::detectors::domain::compile::CompiledCampaign;
use crate::modules::manifest::domain::rules::PhaseRule;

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

#[cfg(test)]
mod tests {
    use goodbones_core::kernel::value::Object;

    use super::*;
    use crate::modules::detectors::domain::compile::compile_campaign;
    use crate::modules::manifest::domain::rules::{CampaignRule, PhaseConcession};

    fn asked(id: &str, attested: bool) -> Value {
        let mut definition = Object::new();
        definition.insert("id", Value::String(id.to_owned()));
        definition.insert("attested", Value::Bool(attested));
        definition.insert("endState", Value::Null);
        definition.insert(
            "objectives",
            Value::Array(vec![Value::String(id.to_owned())]),
        );
        Value::Object(definition)
    }

    fn phase(id: &str, objectives: &[&str], definition: Value) -> PhaseRule {
        PhaseRule {
            id: id.to_owned(),
            intent: None,
            objectives: objectives.iter().map(|one| (*one).to_owned()).collect(),
            attested: false,
            on_touch: None,
            on_ahead: None,
            grows: None,
            end_state: None,
            concessions: Vec::new(),
            hash: digest(&definition),
            definition,
        }
    }

    fn defined(id: &str) -> PhaseRule {
        phase(id, &["x"], asked(id, false))
    }

    fn open(id: &str) -> PhaseRule {
        phase(id, &[], asked(id, false))
    }

    /// The same phase, asking something else.
    fn changed(phase: PhaseRule) -> PhaseRule {
        let definition = asked(&phase.id, true);
        PhaseRule {
            hash: digest(&definition),
            definition,
            ..phase
        }
    }

    fn receipted(phase: PhaseRule) -> PhaseRule {
        PhaseRule {
            concessions: vec![PhaseConcession {
                reason: "r".to_owned(),
                at: "2026-09-20".to_owned(),
                by: None,
            }],
            ..phase
        }
    }

    fn plan(phases: Vec<PhaseRule>) -> CompiledCampaign {
        compile_campaign(&CampaignRule {
            name: "campaign/c".to_owned(),
            id: "c".to_owned(),
            title: None,
            why: None,
            owner: None,
            scope: vec!["^src/".to_owned()],
            extensions: Vec::new(),
            legacy: None,
            shared: None,
            perimeter: None,
            on_touch: None,
            on_ahead: None,
            phases,
            objectives: Vec::new(),
            stale_after: None,
            on_complete: "keep".to_owned(),
        })
        .unwrap()
    }

    fn ladder(ids: &[&str]) -> CompiledCampaign {
        plan(ids.iter().map(|id| defined(id)).collect())
    }

    fn diff(refined: &[&str], changed: &[&str], unreceipted: &[&str]) -> PlanDiff {
        let all = |ids: &[&str]| ids.iter().map(|one| (*one).to_owned()).collect();
        PlanDiff {
            refined: all(refined),
            changed: all(changed),
            unreceipted: all(unreceipted),
        }
    }

    #[test]
    fn a_refinement_is_free_and_a_change_wants_a_receipt() {
        let before = plan_of(&plan(vec![defined("a"), open("b")]));
        let since = |phases| plan_diff_of(&plan(phases), Some(&before));
        assert_eq!(since(vec![defined("a"), open("b")]), PlanDiff::default());
        // The open phase gained criteria, and a phase is new.
        let refined = PhaseRule {
            objectives: vec!["y".to_owned()],
            ..changed(open("b"))
        };
        assert_eq!(since(vec![defined("a"), refined]), diff(&["b"], &[], &[]));
        assert_eq!(
            since(vec![defined("a"), open("b"), open("c")]),
            diff(&["c"], &[], &[])
        );
        // The defined phase changed, changed with a receipt, and went.
        assert_eq!(
            since(vec![changed(defined("a")), open("b")]),
            diff(&[], &["a"], &["a"])
        );
        assert_eq!(
            since(vec![receipted(changed(defined("a"))), open("b")]),
            diff(&[], &["a"], &[])
        );
        assert_eq!(since(vec![open("b")]), diff(&[], &["a"], &["a"]));
        // Nothing recorded: nothing to compare.
        assert_eq!(
            plan_diff_of(&ladder(&["a", "b"]), None),
            PlanDiff::default()
        );
    }

    #[test]
    fn a_phase_inserted_changes_no_other_and_one_moved_past_another_is_changed() {
        let before = plan_of(&ladder(&["a", "b", "c", "d"]));
        assert_eq!(before.version, PlanVersion::Two);
        let since = |ids: &[&str]| plan_diff_of(&ladder(ids), Some(&before));
        assert_eq!(
            since(&["first", "a", "new", "b", "c", "d"]),
            diff(&["first", "new"], &[], &[])
        );
        // Of two that swapped, one moved.
        let swapped = since(&["a", "c", "b", "d"]);
        assert_eq!(swapped.changed.len(), 1);
        assert!(["b", "c"].contains(&swapped.changed[0].as_str()));
        assert_eq!(swapped.unreceipted, swapped.changed);
        assert_eq!(since(&["b", "c", "d", "a"]), diff(&[], &["a"], &["a"]));
        let moved = plan(vec![
            defined("b"),
            defined("c"),
            defined("d"),
            receipted(defined("a")),
        ]);
        assert_eq!(plan_diff_of(&moved, Some(&before)), diff(&[], &["a"], &[]));
    }

    #[test]
    fn a_version_1_plan_is_compared_by_the_digest_that_holds_the_index() {
        let phases = ["a", "b"].iter().enumerate().map(|(index, id)| {
            let Value::Object(mut placed) = asked(id, false) else {
                panic!("an object");
            };
            placed.insert("index", Value::Number(index as f64));
            PlanPhase {
                id: (*id).to_owned(),
                hash: digest(&Value::Object(placed)),
                defined: true,
                concessions: 0.0,
            }
        });
        let recorded = PlanRecord {
            version: PlanVersion::One,
            campaign: "c".to_owned(),
            phases: phases.collect(),
        };
        let since = |phases| plan_diff_of(&plan(phases), Some(&recorded));
        assert_eq!(since(vec![defined("a"), defined("b")]), PlanDiff::default());
        // The insertion that once changed every later phase.
        assert_eq!(
            since(vec![defined("a"), defined("new"), defined("b")]),
            diff(&["new"], &[], &[])
        );
        assert_eq!(
            since(vec![defined("a"), changed(defined("b"))]),
            diff(&[], &["b"], &["b"])
        );
    }
}
