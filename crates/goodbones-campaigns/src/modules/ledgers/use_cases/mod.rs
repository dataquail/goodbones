//! What a host asks of the campaigns, one use-case per file.

pub mod attest_sector;
pub mod clear_objectives;
pub mod concede_objective;
pub mod evaluate_campaigns;
pub mod explain_campaign;
pub mod note_sector;
pub mod nudge_changes;
pub mod nudge_result;
pub mod preview_sector_moves;
pub mod read_base_side;
pub mod replay_history;
pub mod report_campaigns;
pub mod snapshot_campaigns;
pub mod verb_failed;
pub mod view_sector;

#[cfg(test)]
mod tests;
