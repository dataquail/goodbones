//! What an evaluation asks of the world beyond the files, and what the nudge asks of git.

use std::any::Any;

use goodbones_core::ports::FileSystem;
use thiserror::Error;

use super::repositories::{LedgerId, ObjectiveLedger, StoredUnreadable};
use crate::modules::ledgers::domain::git::{Commit, Diff, Unreadable};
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

/// What git did not answer.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum GitFailed {
    #[error("\"{0}\" names no commit here")]
    NoCommit(String),
    #[error("`{0}` failed")]
    Command(String),
    #[error(transparent)]
    Unreadable(#[from] Unreadable),
}

/// A commit's tree on disk, in a folder of its own that is removed when this is dropped.
pub struct MaterializedTree {
    /// Absolute, with no link on the way to it.
    pub root: String,
    /// What removes it.
    pub kept: Box<dyn Any>,
}

/// The repository's history, read and never written.
/// Every path, given or answered, is relative to the manifest's folder, which may lie below the
/// top of the git repository; what changes outside it is not seen.
pub trait GitClient {
    /// The commit a ref names. A ref is resolved here first, and everything after is asked of the
    /// commit.
    fn commit_of(&self, named: &str) -> Result<String, GitFailed>;
    /// The working tree against `base`, or against HEAD; a file git does not track is added whole.
    fn diff(&self, base: Option<&str>) -> Result<Diff, GitFailed>;
    /// The tree at a commit, read as any file is. A path absent there does not exist, cannot be
    /// read and lists nothing.
    fn tree_at<'g>(&'g self, commit: &'g str) -> Box<dyn FileSystem + 'g>;
    /// The tree at a commit, with each of the checkout's `node_modules` linked beside the folder
    /// that has it, entry by entry, so the packs resolve as they would in the checkout, but a
    /// workspace package to the commit's copy of it. Its root is the manifest's folder there, and what is
    /// above that is there too.
    fn materialize(&self, commit: &str) -> Result<MaterializedTree, GitFailed>;
    /// The commits that touched any of the paths, oldest first; only those after `since`, when it
    /// is given.
    fn commits_touching(
        &self,
        paths: &[String],
        since: Option<&str>,
    ) -> Result<Vec<Commit>, GitFailed>;
    /// The files of its own that git writes when `HEAD` moves or the index does, absolute, there
    /// or not. None where there is no repository.
    fn state_files(&self) -> Vec<String>;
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
