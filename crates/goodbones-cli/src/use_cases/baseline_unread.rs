//! What a command that reads the baseline says of one it takes for empty (`baselineWarningOf` in
//! `packages/cli/src/report.ts`): one that is there and cannot be read, or is not a baseline. An
//! absent one says nothing.

use goodbones_core::modules::baseline::domain::ports::BaselineRepository;
use goodbones_core::modules::policy::load::LoadedPolicy;

/// The sentence, without its `warning: `, or `None`. `baseline` says it writes over one that is
/// not a baseline.
pub(crate) fn baseline_unread_use_case(
    policy: &LoadedPolicy<'_>,
    baselines: &dyn BaselineRepository,
    command: &str,
) -> Option<String> {
    let at = policy.config.baseline.as_deref()?;
    let unreadable = baselines.find_one(at).err()?;
    Some(if command == "baseline" {
        unreadable.said_by_baseline()
    } else {
        unreadable.to_string()
    })
}
