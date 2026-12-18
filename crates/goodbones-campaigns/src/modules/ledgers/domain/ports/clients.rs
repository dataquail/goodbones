//! What an evaluation asks of the world beyond the files, and what the nudge asks of git.

use std::any::Any;

use goodbones_core::ports::FileSystem;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use super::repositories::{LedgerId, ObjectiveLedger, StoredUnreadable};
use crate::modules::ledgers::domain::base_side::BaseSide;
use crate::modules::ledgers::domain::git::{Commit, Diff};
use crate::modules::ledgers::domain::sector_record::root::SectorRecord;

/// A `command` measure's output: what it printed, whatever its exit code, or `None` when it
/// could not be run.
pub trait MeasureCommandsClient {
    fn output_of(&self, command: &str) -> Option<String>;
}

/// Who is at the keyboard: the email git is configured with, else the one the environment
/// carries. `None` when neither says.
pub trait AuthorClient {
    fn email(&self) -> Option<String>;
}

/// `authorOf`: the author a record names. `--by` as it was given, unless it is empty.
pub fn author_of(given: Option<&str>, client: &dyn AuthorClient) -> Option<String> {
    match given {
        Some(given) if !given.is_empty() => Some(given.to_owned()),
        _ => client.email(),
    }
}

/// What git did not answer.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GitFailed {
    #[error("\"{0}\" names no commit here")]
    NoCommit(String),
    #[error("`{0}` failed")]
    Command(String),
}

/// A commit's tree on disk, in a folder of its own that is removed when this is dropped.
pub struct MaterializedTree {
    /// Absolute, with no link on the way to it.
    pub root: String,
    /// What removes it.
    pub kept: Box<dyn Any>,
}

/// The repository's history, read and never written.
pub trait GitClient {
    /// The commit a ref names. A ref is resolved here first, and everything after is asked of the
    /// commit.
    fn commit_of(&self, named: &str) -> Result<String, GitFailed>;
    /// The working tree against `base`, or against HEAD; a file git does not track is added whole.
    fn diff(&self, base: Option<&str>) -> Result<Diff, GitFailed>;
    /// The tree at a commit, read as any file is. A path absent there does not exist, cannot be
    /// read and lists nothing.
    fn tree_at<'g>(&'g self, commit: &'g str) -> Box<dyn FileSystem + 'g>;
    /// The tree at a commit, with the repository's `node_modules` linked beside it, so the packs
    /// resolve as they would in the checkout.
    fn materialize(&self, commit: &str) -> Result<MaterializedTree, GitFailed>;
    /// The commits that touched any of the paths, oldest first; only those after `since`, when it
    /// is given.
    fn commits_touching(
        &self,
        paths: &[String],
        since: Option<&str>,
    ) -> Result<Vec<Commit>, GitFailed>;
}

/// The ledgers as a commit has them: one, or one sector's record.
pub trait LedgersAtClient {
    fn ledger(
        &self,
        commit: &str,
        id: LedgerId<'_>,
    ) -> Result<Option<ObjectiveLedger>, StoredUnreadable>;
    fn sector_record(
        &self,
        commit: &str,
        campaign: &str,
        sector: &str,
    ) -> Result<Option<SectorRecord>, StoredUnreadable>;
}

/// Everything a base side's answer depends on beside the tools that gave it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BaseSideKey {
    pub commit: String,
    /// What was walked, as it was asked.
    pub roots: Vec<String>,
    /// The manifest named, or `None` for the one discovered there.
    pub manifest: Option<String>,
    /// What `localeCompare` sorted by.
    pub locale: Option<String>,
}

/// The base sides already evaluated. A convenience: what it cannot keep or read back is evaluated
/// again.
pub trait BaseSidesClient {
    fn read(&self, key: &BaseSideKey) -> Option<BaseSide>;
    fn write(&self, key: &BaseSideKey, side: &BaseSide);
}
