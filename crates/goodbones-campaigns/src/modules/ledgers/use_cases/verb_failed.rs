//! Why a verb that writes a record did not, which each of them answers with.

use thiserror::Error;

use crate::modules::ledgers::domain::ports::repositories::StoreFailed;
use crate::modules::ledgers::domain::services::campaign_report::BY_HAND;
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

/// Why a verb that writes did not.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VerbFailed {
    /// It was asked for something it does not do, in the sentence that says so.
    #[error("{0}")]
    Refused(String),
    /// Files the campaign needs were not parsed (ADR 6).
    #[error("campaign {campaign} is held, so nothing was written: goodbones could not parse {}, and what the campaign counts may depend on what is there. Fix what does not parse, or leave out of `resolve.scopes` a source that goodbones is not to read.", files.join(", "))]
    Held {
        campaign: String,
        files: Vec<String>,
    },
    /// Files that may be valid no longer show what a ledger carries of them.
    #[error("campaign {campaign} is held, so nothing was written: goodbones could not parse {}, where a script or its tag was refused that may be the component's own, and the ledger carries what it does not find there: {}. {BY_HAND}", files.join(", "), entries.join(", "))]
    Missed {
        campaign: String,
        files: Vec<String>,
        entries: Vec<String>,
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
    let campaign = evaluation.rule.id.clone();
    let refused = evaluation.refused();
    if refused.is_empty() {
        let missed = evaluation.missed.iter();
        return Err(VerbFailed::Missed {
            campaign,
            files: evaluation.unparsed.clone(),
            entries: missed
                .map(|one| format!("{} · {} · {}", one.objective, one.sector, one.entry))
                .collect(),
        });
    }
    Err(VerbFailed::Held {
        campaign,
        files: refused.into_iter().map(ToOwned::to_owned).collect(),
    })
}
