//! The port the baseline is kept behind.

use crate::modules::baseline::domain::baseline::Baseline;

/// Where a baseline is kept. `path` is the manifest's `baseline`, relative to the repository.
pub trait BaselineRepository {
    /// The baseline at `path`; the empty one when there is none. One that is there and cannot be
    /// read, or is not a baseline, is a failure saying why.
    fn find_one(&self, path: &str) -> Result<Baseline, BaselineUnreadable>;
    /// Writes `baseline` to `path` in the oracle's bytes.
    fn save(&self, path: &str, baseline: &Baseline) -> Result<(), BaselineWriteFailed>;
}

/// A baseline that could not be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("could not write the baseline to {path}: {detail}")]
pub struct BaselineWriteFailed {
    pub path: String,
    pub detail: String,
}

/// A baseline that is there and cannot be read (in the system's words), or is not a baseline.
/// The message is the oracle's (`unreadBaselineWarning` in `packages/core/src/core/baseline.ts`).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "the baseline {path} cannot be read, so it carries nothing and every violation reports: {reason}"
)]
pub struct BaselineUnreadable {
    /// As the manifest writes it.
    pub path: String,
    pub reason: String,
}

impl BaselineUnreadable {
    /// What `architecture baseline` says of it before it writes over it.
    pub fn written_anew(&self) -> String {
        format!(
            "the baseline {} cannot be read, so it is written anew from the tree: {}",
            self.path, self.reason
        )
    }
}
