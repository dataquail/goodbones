//! Every campaign over the files it sees (`evaluate-campaigns.use-case.ts`).

use goodbones_core::modules::policy::load::LoadedPolicy;

use crate::load::extension::CampaignPolicy;
use crate::modules::ledgers::domain::services::campaign_evaluation::{
    Readers, WorldAsks, evaluate_campaigns_over,
};
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;
use crate::modules::sectors::domain::sectors::SectorError;

pub fn evaluate_campaigns_use_case<'r>(
    policy: &LoadedPolicy<'_>,
    family: &'r CampaignPolicy,
    files: &[String],
    readers: &Readers<'_>,
    asks: &WorldAsks<'_>,
) -> Result<Vec<CampaignEvaluation<'r>>, SectorError> {
    evaluate_campaigns_over(policy, family, &family.ledgers, files, readers, asks)
}
