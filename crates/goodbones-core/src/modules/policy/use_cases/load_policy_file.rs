//! A policy from the manifest file a host names or discovers (`loadPolicyFromFile` in
//! `packages/cli/src/config-loader.ts`), with the packs and the extensions the host composes
//! handed in: the core names none of them.

use crate::kernel::clock::now_of;
use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::paths;
use crate::kernel::value::Value;
use crate::modules::manifest::domain::manifest::UninstalledExtension;
use crate::modules::manifest::infrastructure::manifest_file::{
    find_manifest_file, read_manifest_file,
};
use crate::modules::policy::load::{LoadPolicyInput, LoadedPolicy, PolicyExtension, load_policy};
use crate::ports::{FileSystem, Language, ModuleReader};

/// A host's look at a manifest it has read, before it is decoded: what it refuses that the core
/// would not, and what it loads that the manifest names (a campaign's `fn` modules). It is handed
/// the manifest's path, every file it was read from (that one and each `include`), and its value.
pub type ManifestScreen<'s> = &'s dyn Fn(&str, &[String], &Value) -> Result<(), LoadError>;

/// What a host composes a policy from.
pub struct LoadPolicyFileInput<'i, 'a> {
    /// The repository, absolute.
    pub repo_root: &'i str,
    /// The manifest the host names (`ARCHITECTURE_CONFIG`, `--against`), relative to the
    /// repository; `None` discovers it by name.
    pub config: Option<&'i str>,
    pub languages: &'a [&'a dyn Language],
    pub file_system: &'i dyn FileSystem,
    /// What runs a JavaScript manifest; without it, one is refused.
    pub modules: Option<&'i dyn ModuleReader>,
    pub extensions: &'i [&'i dyn PolicyExtension],
    pub uninstalled: &'i [UninstalledExtension],
    pub screen: Option<ManifestScreen<'i>>,
    /// `ARCHITECTURE_NOW`, as the environment has it.
    pub pinned_now: Option<&'i str>,
    /// The process's clock, in epoch milliseconds.
    pub clock: f64,
}

/// The manifest's absolute path: named, or discovered as `architecture.yaml`, `.yml`, `.json` or
/// `.config.mjs`, exactly one of which may be present.
pub fn manifest_path_of(
    file_system: &dyn FileSystem,
    repo_root: &str,
    config: Option<&str>,
) -> Result<String, ConfigInvalid> {
    match config {
        Some(named) => Ok(paths::resolve(repo_root, named)),
        None => find_manifest_file(file_system, repo_root),
    }
}

/// The policy, and the manifest's absolute path. Discovery, the read, the screen, the clock and
/// the load fail in that order, as the TypeScript host's do.
pub fn load_policy_file_use_case<'a>(
    input: &LoadPolicyFileInput<'_, 'a>,
) -> Result<(LoadedPolicy<'a>, String), LoadError> {
    let config_path = manifest_path_of(input.file_system, input.repo_root, input.config)?;
    let read = read_manifest_file(input.file_system, input.modules, &config_path)?;
    if let Some(screen) = input.screen {
        screen(&config_path, &read.files, &read.manifest)?;
    }
    let now = now_of(input.pinned_now, input.clock)
        .map_err(|error| LoadError::Thrown(error.to_string()))?;
    let policy = load_policy(&LoadPolicyInput {
        repo_root: input.repo_root,
        config_path: &config_path,
        manifest: &read.manifest,
        locate: read.locate.as_ref(),
        languages: input.languages,
        file_system: input.file_system,
        extensions: input.extensions,
        uninstalled: input.uninstalled,
        now,
    })?;
    Ok((policy, config_path))
}

/// The same composition for a manifest the host holds as a value, as if it were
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
