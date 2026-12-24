//! `goodbones baseline`: every violation the tree produces, recorded as debt.

use goodbones_core::kernel::paths;
use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::baseline::use_cases::write_baseline::{
    WriteBaselineError, write_baseline_use_case as write,
};
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;

use crate::domain::CliFailure;
use crate::evaluation::Tree;

/// What was written: how many entries, and where, repo-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub entries: usize,
    pub path: String,
}

pub(crate) fn write_baseline_use_case(
    tree: &Tree<'_, '_>,
    baselines: &dyn BaselineRepository,
    config_path: &str,
) -> Result<Written, CliFailure> {
    let policy = tree.policy;
    let Some(at) = policy.config.baseline.clone() else {
        return Err(CliFailure::new(
            WriteBaselineError::NoBaselinePath.to_string(),
        ));
    };
    let found = tree.findings(config_path, &tree.facts(), CollectOptions::default())?;
    // The entries of a file that was not parsed do not fire, and would be dropped as fixed.
    let unparsed = &found.tree.findings.unparsed;
    if !unparsed.is_empty() {
        return Err(CliFailure::new(format!(
            "the baseline was not written: goodbones could not parse {}, so what fires there is not known. Fix what does not parse, or leave out of `resolve.scopes` what goodbones is not to read.",
            unparsed.join(", ")
        )));
    }
    let baseline = write(baselines, Some(&at), &found.tree.findings.violations)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    Ok(Written {
        entries: baseline.entries.len(),
        path: paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, &at)),
    })
}
