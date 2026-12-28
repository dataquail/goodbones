//! `goodbones baseline`: every violation the tree produces, recorded as debt.

use goodbones_core::kernel::paths;
use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::baseline::use_cases::write_baseline::{
    WriteBaselineError, write_baseline_use_case as write,
};
use goodbones_core::modules::policy::domain::unread::{unread_line, ways_out};
use goodbones_core::modules::policy::load::LoadedPolicy;
use goodbones_core::modules::policy::use_cases::collect_findings::CollectOptions;
use goodbones_core::modules::policy::use_cases::evaluate_tree::{Evaluated, FactsCache};

use crate::domain::CliFailure;
use crate::evaluation::Tree;

/// What was written: how many entries, and where, repo-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Written {
    pub entries: usize,
    pub path: String,
}

/// The entries of the baseline there is that are about an unsure file and no longer fire.
fn missed_in(
    baselines: &dyn BaselineRepository,
    at: &str,
    tree: &Evaluated,
    cache: &FactsCache<'_, '_>,
    policy: &LoadedPolicy<'_>,
) -> Vec<String> {
    let Ok(baseline) = baselines.find_one(at) else {
        return Vec::new();
    };
    let mut stale = baseline.stale_entries_of(&tree.findings.violations);
    if !stale.is_empty() {
        let about: Vec<String> = policy
            .evaluated(&tree.files)
            .iter()
            .filter(|file| cache.is_unsure(file))
            .map(|file| format!("|{file}|"))
            .collect();
        stale.retain(|entry| about.iter().any(|one| entry.contains(one)));
    }
    stale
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
    let cache = tree.facts();
    let found = tree.findings(config_path, &cache, CollectOptions::default())?;
    // The entries of a file that was not parsed do not fire, and would be dropped as fixed.
    let unparsed = &found.tree.findings.unparsed;
    if !unparsed.is_empty() {
        let named = |file: &String| {
            policy
                .why_unread(file)
                .map_or_else(|| file.clone(), |why| format!("{file} ({why})"))
        };
        return Err(CliFailure::new(format!(
            "the baseline was not written: goodbones could not parse {}, so what fires there is not known. Fix what does not parse. A source, not a manifest, can be left out of `resolve.scopes` instead, and out of the rules of the nodes over it.",
            unparsed.iter().map(named).collect::<Vec<_>>().join(", ")
        )));
    }
    let unread = &found.tree.findings.unread;
    if !unread.is_empty() {
        let lines: Vec<String> = unread.iter().map(unread_line).collect();
        return Err(CliFailure::new(format!(
            "the baseline was not written: no pack reads files that a node states a rule over, so what fires there is not known. {}\n  {}",
            ways_out(unread),
            lines.join("\n  ")
        )));
    }
    // Nor what no longer fires in a component where a script was refused that may be its own.
    let missed = missed_in(baselines, &at, &found.tree, &cache, policy);
    if !missed.is_empty() {
        return Err(CliFailure::new(format!(
            "the baseline was not written: a script or its tag was refused that may be the component's own, and entries of the baseline no longer fire there: {}. Fix the script. If the component is valid as it is and they are gone for good, take them out of the baseline by hand.",
            missed.join(", ")
        )));
    }
    let baseline = write(baselines, Some(&at), &found.tree.findings.violations)
        .map_err(|error| CliFailure::new(error.to_string()))?;
    Ok(Written {
        entries: baseline.entries.len(),
        path: paths::relative(&policy.repo_root, &paths::resolve(&policy.repo_root, &at)),
    })
}
