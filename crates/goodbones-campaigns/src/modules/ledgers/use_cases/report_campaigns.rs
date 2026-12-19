//! What `check` reads of every campaign: the reports, why they fail, and the hits that count.

use crate::load::campaign_policy::CampaignPolicy;
use crate::modules::ledgers::domain::services::campaign_report::{
    CampaignReport, LedgeredHit, campaign_failures_of, campaign_reports_of, ledgered_hits_of,
};
use crate::modules::phases::domain::campaign_state::CampaignEvaluation;

pub struct ReportedCampaigns<'h> {
    pub reports: Vec<CampaignReport>,
    /// In the order `check` explains them; none when every campaign is ok.
    pub failures: Vec<String>,
    pub hits: Vec<LedgeredHit<'h>>,
}

pub fn report_campaigns_use_case<'h>(
    family: &CampaignPolicy,
    now: f64,
    evaluations: &'h [CampaignEvaluation<'_>],
) -> ReportedCampaigns<'h> {
    let reports = campaign_reports_of(&family.ledgers, now, evaluations);
    ReportedCampaigns {
        failures: campaign_failures_of(&reports),
        hits: ledgered_hits_of(&family.ledgers, evaluations),
        reports,
    }
}
