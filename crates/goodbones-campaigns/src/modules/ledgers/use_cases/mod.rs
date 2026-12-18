//! What a host asks of the campaigns, one use-case per file.

pub mod attest_sector;
pub mod clear_objectives;
pub mod concede_objective;
pub mod evaluate_campaigns;
pub mod explain_campaign;
pub mod note_sector;
pub mod nudge;
pub mod nudge_changes;
pub mod preview_sector_moves;
pub mod read_base_side;
pub mod replay_history;
pub mod report_campaigns;
pub mod snapshot_campaigns;
pub mod view_sector;

use thiserror::Error;

use crate::modules::ledgers::domain::ports::repositories::StoreFailed;

/// Why a verb that writes did not.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VerbFailed {
    /// It was asked for something it does not do, in the sentence that says so.
    #[error("{0}")]
    Refused(String),
    #[error("Error: {0}")]
    Store(#[from] StoreFailed),
}

#[cfg(test)]
mod tests;
