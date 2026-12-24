//! Why a verb that writes a record did not, which each of them answers with.

use thiserror::Error;

use crate::modules::ledgers::domain::ports::repositories::StoreFailed;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// Why a verb that writes did not.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VerbFailed {
    /// It was asked for something it does not do, in the sentence that says so.
    #[error("{0}")]
    Refused(String),
    /// Files the campaign needs were not parsed (ADR 6).
    #[error("campaign {campaign} is held, so nothing was written: goodbones could not parse {}, and what the campaign counts depends on what is there. Fix what does not parse, or leave out of `resolve.scopes` what goodbones is not to read.", files.join(", "))]
    Held {
        campaign: String,
        files: Vec<String>,
    },
    #[error("Error: {0}")]
    Store(#[from] StoreFailed),
}

/// Refuses what would write a ledger, or judge a diff, by a tree that was not all read. A verb over
/// several campaigns asks it of each before it writes for any.
pub fn refuse_held(evaluation: &CampaignEvaluation<'_>) -> Result<(), VerbFailed> {
    if evaluation.unparsed.is_empty() {
        return Ok(());
    }
    Err(VerbFailed::Held {
        campaign: evaluation.rule.id.clone(),
        files: evaluation.unparsed.clone(),
    })
}
