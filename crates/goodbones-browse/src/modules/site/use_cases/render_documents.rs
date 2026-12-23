//! The two models as the JSON documents the page fetches. An export writes them and a server
//! answers with them, so there is one rendering.

use serde::Serialize;

use crate::modules::atlas::domain::document::Atlas;
use crate::modules::campaign_view::use_cases::campaign_view_result::CampaignView;

/// Both models of one evaluation. It owns all it holds, so a server may keep it and hand it
/// between threads.
#[derive(Debug, Clone, PartialEq)]
pub struct Collected {
    pub atlas: Atlas,
    pub campaigns: CampaignView,
}

/// `atlas.json`, `campaigns.json` and `status.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Documents {
    pub atlas: String,
    pub campaigns: String,
    pub status: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status<'s> {
    name: &'s str,
    generated_at: &'s str,
    live: bool,
}

/// `live` is whether a feed says when the repository changes.
pub fn render_documents_use_case(
    collected: &Collected,
    live: bool,
) -> Result<Documents, serde_json::Error> {
    Ok(Documents {
        atlas: serde_json::to_string(&collected.atlas)?,
        campaigns: serde_json::to_string(&collected.campaigns)?,
        status: serde_json::to_string(&Status {
            name: &collected.atlas.name,
            generated_at: &collected.atlas.generated_at,
            live,
        })?,
    })
}
