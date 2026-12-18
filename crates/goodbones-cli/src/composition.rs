//! This host's composition of a policy: the TypeScript and Rust packs, the cargo family, and a
//! screen that refuses the campaigns family until this engine carries it (#172). Loading itself
//! is the core's (`load_policy_file_use_case`).

use goodbones_core::kernel::errors::{ConfigInvalid, LoadError};
use goodbones_core::kernel::value::Value;
use goodbones_core::modules::manifest::domain::manifest::UninstalledExtension;
use goodbones_core::modules::policy::load::{LoadedPolicy, PolicyExtension};
use goodbones_core::modules::policy::use_cases::load_policy_file::{
    LoadPolicyFileInput, load_policy_file_use_case, load_policy_value_use_case,
    manifest_path_of as core_manifest_path_of,
};
use goodbones_core::ports::{FileSystem, Language};

use goodbones_cargo::CargoExtension;
use goodbones_rust::{RustLanguage, rust_language};
use goodbones_typescript::{TypescriptLanguage, typescript_language};

use crate::domain::CliFailure;
use crate::host::Host;
use crate::infrastructure::CargoWorkspaceLive;

/// The language packs this bin carries. The Rust pack reads its workspace index through the
/// file system it is handed, so it is built per tree.
pub struct Packs<'fs> {
    typescript: TypescriptLanguage,
    rust: RustLanguage<'fs>,
}

pub fn packs(file_system: &dyn FileSystem) -> Packs<'_> {
    Packs {
        typescript: typescript_language(),
        rust: rust_language(file_system),
    }
}

impl Packs<'_> {
    /// The packs, TypeScript first: the default of a manifest that names no language.
    pub fn languages(&self) -> [&dyn Language; 2] {
        [&self.typescript, &self.rust]
    }

    /// The workspace's manifests, read through the index the Rust pack holds.
    pub fn cargo_workspace(&self) -> CargoWorkspaceLive<'_> {
        CargoWorkspaceLive::new(self.rust.rust_extractor())
    }
}

/// The families the core does not own that this bin carries.
const EXTENSIONS: [&dyn PolicyExtension; 1] = [&CargoExtension];

/// The keys of the `campaigns` family, which this bin carries from #172. A manifest using one is
/// refused before it is decoded, in words that say where the support is.
const CAMPAIGN_KEYS: [&str; 2] = ["campaigns", "ledger"];

fn uninstalled() -> Vec<UninstalledExtension> {
    vec![UninstalledExtension {
        manifest_keys: CAMPAIGN_KEYS.iter().map(|key| (*key).to_owned()).collect(),
        install: "@goodbones/campaigns".to_owned(),
    }]
}

fn refuse_campaigns(config_path: &str, manifest: &Value) -> Result<(), LoadError> {
    let Value::Object(object) = manifest else {
        return Ok(());
    };
    match CAMPAIGN_KEYS.iter().find(|key| object.contains_key(key)) {
        None => Ok(()),
        Some(key) => Err(LoadError::Config(ConfigInvalid {
            config_path: config_path.to_owned(),
            detail: format!(
                "`{key}` belongs to the campaigns family, which this engine does not carry yet: it arrives with #172 of epic #162. Until then, run the TypeScript bin (@goodbones/cli) over a manifest with campaigns."
            ),
        })),
    }
}

fn input_of<'i, 'h>(
    host: &'i Host<'h>,
    config: Option<&'i str>,
    uninstalled: &'i [UninstalledExtension],
) -> LoadPolicyFileInput<'i, 'h> {
    LoadPolicyFileInput {
        repo_root: &host.repo_root,
        config,
        languages: host.languages,
        file_system: host.file_system,
        extensions: &EXTENSIONS,
        uninstalled,
        screen: Some(&refuse_campaigns),
        pinned_now: host.now.as_deref(),
        clock: host.clock,
    }
}

/// The manifest's absolute path: named, or discovered.
pub fn manifest_path_of(host: &Host<'_>, config: Option<&str>) -> Result<String, CliFailure> {
    core_manifest_path_of(host.file_system, &host.repo_root, config)
        .map_err(|error| CliFailure::new(format!("ConfigInvalid: {error}")))
}

/// The policy the manifest at `config` (or the discovered one) states, and its absolute path.
pub fn load_policy_from_file<'h>(
    host: &Host<'h>,
    config: Option<&str>,
) -> Result<(LoadedPolicy<'h>, String), CliFailure> {
    let uninstalled = uninstalled();
    load_policy_file_use_case(&input_of(host, config, &uninstalled))
        .map_err(|error| CliFailure::of_load(&error))
}

/// A manifest the host holds as a value, as if it were `architecture.yaml`.
pub fn load_policy_from_manifest<'h>(
    host: &Host<'h>,
    manifest: &Value,
) -> Result<LoadedPolicy<'h>, LoadError> {
    let uninstalled = uninstalled();
    load_policy_value_use_case(&input_of(host, None, &uninstalled), manifest)
}
