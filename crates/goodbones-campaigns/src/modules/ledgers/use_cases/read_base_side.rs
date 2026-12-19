//! The exact mode's "before" (`read-base-side.use-case.ts`): the campaigns evaluated over the tree
//! at a commit, through a policy loaded from that tree, so `imports`, `requires` and `report`
//! terms say what the base tree said. It is a whole run of every tool a `report` or a `command`
//! names, every time: what those and the linked `node_modules` answer is not the commit's alone,
//! so an answer from an earlier run could be another one's.

use crate::modules::ledgers::domain::base_side::BaseSide;
use crate::modules::ledgers::domain::ports::clients::{GitClient, GitFailed};

/// `evaluate` is handed the tree's root, and the tree is gone once it has answered, or failed.
pub fn read_base_side_use_case<E: From<GitFailed>>(
    git: &dyn GitClient,
    commit: &str,
    evaluate: impl FnOnce(&str) -> Result<BaseSide, E>,
) -> Result<BaseSide, E> {
    let tree = git.materialize(commit)?;
    evaluate(&tree.root)
}
