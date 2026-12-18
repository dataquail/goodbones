//! `architecture baseline`: every violation the tree produces, recorded as debt.

use goodbones_core::kernel::paths;
use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::baseline::use_cases::write_baseline::{
    WriteBaselineError, write_baseline_use_case as write,
};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::ports::FileSystem;

use crate::domain::CliFailure;
use crate::ports::Workspace;
use goodbones_core::modules::policy::use_cases::evaluate_tree::evaluate_tree_use_case;

/// What was written: how many entries, and where, repo-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Written {
    pub entries: usize,
    pub path: String,
}

pub fn write_baseline_use_case(
    policy: &LoadedPolicy<'_>,
    file_system: &dyn FileSystem,
    workspace: &dyn Workspace,
    baselines: &dyn BaselineRepository,
    roots: &[String],
    config_path: &str,
) -> Result<Written, CliFailure> {
    let Some(at) = policy.config.baseline.clone() else {
        return Err(CliFailure::new(
            WriteBaselineError::NoBaselinePath.to_string(),
        ));
    };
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
    let baseline = write(baselines, Some(&at), &evaluated.findings.violations)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    Ok(Written {
        entries: baseline.entries.len(),
        path: paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, &at)),
    })
}
