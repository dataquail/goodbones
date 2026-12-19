//! The port the baseline is kept behind.

use crate::modules::baseline::domain::baseline::Baseline;

/// Where a baseline is kept. `path` is the manifest's `baseline`, relative to the repository.
pub trait BaselineRepository {
    /// The baseline at `path`. An absent or unreadable one carries nothing, the safe direction:
    /// every violation reports.
    fn find_one(&self, path: &str) -> Baseline;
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
