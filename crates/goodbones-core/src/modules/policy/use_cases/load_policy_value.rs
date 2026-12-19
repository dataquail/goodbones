//! A policy from a manifest the host holds as a value, composed as one read from a file is.

use crate::kernel::clock::now_of;
use crate::kernel::errors::LoadError;
use crate::kernel::paths;
use crate::kernel::value::Value;
use crate::modules::policy::load::{LoadPolicyInput, LoadedPolicy, load_policy};
use crate::modules::policy::use_cases::load_policy_file::LoadPolicyFileInput;

/// The composition of `load_policy_file_use_case` for a manifest the host holds as a value, as if it were
/// `architecture.yaml` at the root (what `infer` resolves through, and proves loads).
pub fn load_policy_value_use_case<'a>(
    input: &LoadPolicyFileInput<'_, 'a>,
    manifest: &Value,
) -> Result<LoadedPolicy<'a>, LoadError> {
    let now = now_of(input.pinned_now, input.clock)
        .map_err(|error| LoadError::Thrown(error.to_string()))?;
    load_policy(&LoadPolicyInput {
        repo_root: input.repo_root,
        config_path: &paths::resolve(input.repo_root, "architecture.yaml"),
        manifest,
        locate: None,
        languages: input.languages,
        file_system: input.file_system,
        extensions: input.extensions,
        uninstalled: input.uninstalled,
        now,
    })
}
