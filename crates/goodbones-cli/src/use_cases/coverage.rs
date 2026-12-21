//! `architecture coverage`: how much of the tree the policy reaches, per family.

use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::measure_coverage::{
    CoverageMeasure, measure_coverage_use_case,
};

use crate::domain::CliFailure;
use crate::ports::Workspace;

pub(crate) fn coverage_use_case(
    policy: &LoadedPolicy<'_>,
    workspace: &dyn Workspace,
    roots: &[String],
) -> Result<CoverageMeasure, CliFailure> {
    let files = workspace
        .source_files(&policy.languages, roots)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    measure_coverage_use_case(policy, &files).map_err(|error| CliFailure::new(error.to_string()))
}
