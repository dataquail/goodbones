//! `goodbones check`: every finding, held to the baseline, the ledgers, the floors and the
//! ceilings.

use std::collections::BTreeMap;

use goodbones_campaigns::modules::ledgers::domain::services::campaign_report::CampaignReport;
use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::policy::domain::check::{CheckOutcome, ReportInput};
use goodbones_core::modules::policy::use_cases::check_report::check_report_use_case;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;

use crate::campaigns::campaigns_said;
use crate::domain::CliFailure;
use crate::evaluation::Tree;

pub(crate) struct Checked {
    pub outcome: CheckOutcome,
    pub campaigns: Vec<CampaignReport>,
    /// Why the campaigns fail, in the order `check` explains them.
    pub campaign_failures: Vec<String>,
    /// Of the files that did not parse, those whose scope is for another language than theirs, with
    /// what is said of that.
    pub handed_wrong: BTreeMap<String, String>,
}

pub(crate) fn check_use_case(
    tree: &Tree<'_, '_>,
    baselines: &dyn BaselineRepository,
    config_path: &str,
) -> Result<Checked, CliFailure> {
    let found = tree.findings(config_path, &tree.facts(), CollectOptions::default())?;
    let said = campaigns_said(tree.policy, &found.campaigns)?;
    let manifest = tree.workspace.manifest_identity(config_path);
    let outcome = check_report_use_case(
        tree.policy,
        baselines,
        &found.tree.findings,
        ReportInput {
            roots: tree.roots,
            files: &found.tree.files,
            manifest: &manifest,
            campaigns: &said.input,
        },
    )
    .map_err(|error| CliFailure::new(error.to_string()))?;
    let unparsed = outcome.report.unparsed.iter();
    let handed_wrong = unparsed
        .filter_map(|file| Some((file.clone(), tree.policy.why_unread(file)?)))
        .collect();
    Ok(Checked {
        handed_wrong,
        outcome,
        campaigns: said.reports,
        campaign_failures: said.failures,
    })
}
