//! What the campaigns contribute to the verbs that are not theirs
//! (`packages/cli/src/campaigns/live.ts`): the hits and reports `check` and `conformance` carry,
//! and the reports every verb that evaluates a campaign reads first.

use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::CampaignReport;
use goodbones_campaigns::modules::ledgers::use_cases::report_campaigns::report_campaigns_use_case;
use goodbones_campaigns::modules::ledgers::use_cases::snapshot_campaigns::snapshot_campaigns_use_case;
use goodbones_campaigns::modules::phases::domain::campaign_state::CampaignEvaluation;
use goodbones_core::modules::policy::domain::check::CampaignsInput;
use goodbones_core::modules::policy::domain::report::ReportedViolation;
use goodbones_core::modules::policy::load::LoadedPolicy;

use crate::domain::CliFailure;
use crate::evaluation::family_of;

/// What the campaigns say of a tree.
#[derive(Default)]
pub(crate) struct CampaignsSaid {
    /// What the core's report carries of them.
    pub input: CampaignsInput,
    pub reports: Vec<CampaignReport>,
    /// Why they fail `check`, in the order it explains them.
    pub failures: Vec<String>,
}

pub(crate) fn campaigns_said(
    policy: &LoadedPolicy<'_>,
    evaluations: &[CampaignEvaluation<'_>],
) -> Result<CampaignsSaid, CliFailure> {
    let Some(family) = family_of(policy) else {
        return Ok(CampaignsSaid::default());
    };
    let reported = report_campaigns_use_case(family, policy.now, evaluations);
    let hits = reported.hits.iter().map(|one| ReportedViolation {
        ledgered: one.ledgered,
        objective: Some(one.hit.objective.clone()),
        sector: Some(one.hit.sector.clone()),
        entry: Some(one.hit.entry.clone()),
        ..ReportedViolation::of(&one.hit.violation, false)
    });
    let mut documents = Vec::new();
    for report in &reported.reports {
        documents.push(
            serde_json::to_value(report).map_err(|error| CliFailure::new(error.to_string()))?,
        );
    }
    Ok(CampaignsSaid {
        input: CampaignsInput {
            hits: hits.collect(),
            reports: documents,
            failures: reported.failures.len(),
            snapshot: snapshot_campaigns_use_case(family, policy.now, evaluations),
        },
        reports: reported.reports,
        failures: reported.failures,
    })
}

/// Every `report` a campaign names, read before any file asks: one that does not parse is
/// refused. The verbs that evaluate a campaign ask for it.
pub(crate) fn read_reports(policy: &LoadedPolicy<'_>) -> Result<(), CliFailure> {
    family_of(policy).map_or(Ok(()), |family| {
        family
            .read_reports()
            .map_err(|detail| CliFailure::new(format!("Error: {detail}")))
    })
}
