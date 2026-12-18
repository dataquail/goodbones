//! The exact mode's "before" (`read-base-side.use-case.ts`): the campaigns evaluated over the tree
//! at a commit, through a policy loaded from that tree, so `imports`, `requires` and `report`
//! terms say what the base tree said. A whole run of every tool a `report` names, so the answer is
//! kept.

use crate::modules::ledgers::domain::base_side::{BaseSide, EvaluatedBase};
use crate::modules::ledgers::domain::ports::clients::{
    BaseSideKey, BaseSidesClient, GitClient, GitFailed,
};

/// Only a settled answer is kept: another would stand for the commit after what it leaned on has
/// changed. `evaluate` is handed the tree's root, and the tree is gone once it has answered, or failed.
pub fn read_base_side_use_case<E: From<GitFailed>>(
    git: &dyn GitClient,
    kept: &dyn BaseSidesClient,
    key: &BaseSideKey,
    evaluate: impl FnOnce(&str) -> Result<EvaluatedBase, E>,
) -> Result<BaseSide, E> {
    if let Some(side) = kept.read(key) {
        return Ok(side);
    }
    let tree = git.materialize(&key.commit)?;
    let found = evaluate(&tree.root)?;
    if found.settled && found.side.is_measured() {
        kept.write(key, &found.side);
    }
    Ok(found.side)
}
