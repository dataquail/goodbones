//! `architecture check`: every finding, held to the baseline, the floors and the ceilings.

use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::policy::domain::check::{CampaignsInput, CheckOutcome, ReportInput};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::check_report::check_report_use_case;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::ports::Workspace;
use goodbones_core::modules::policy::use_cases::evaluate_tree::evaluate_tree_use_case;

pub fn check_use_case(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    workspace: &dyn Workspace,
    baselines: &dyn BaselineRepository,
    roots: &[String],
    config_path: &str,
) -> Result<CheckOutcome, CliFailure> {
    let walked = workspace
        .source_files(&policy.languages, roots)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    let evaluated = evaluate_tree_use_case(
        policy,
        file_system,
        walked,
        config_path,
        CollectOptions::default(),
    )
    .map_err(|error| CliFailure::new(error.to_string()))?;
    let manifest = workspace.manifest_identity(config_path);
    let campaigns = CampaignsInput::default();
    check_report_use_case(
        policy,
        baselines,
        &evaluated.findings,
        ReportInput {
            roots,
            files: &evaluated.files,
            manifest: &manifest,
            campaigns: &campaigns,
        },
    )
    .map_err(|error| CliFailure::new(error.to_string()))
}
