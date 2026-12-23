//! A policy from the manifest file a host names or discovers (`loadPolicyFromFile` in
//! `packages/cli/src/config-loader.ts`), with the packs and the extensions the host composes
//! handed in: the core names none of them.

use crate::kernel::clock::now_of;
use crate::kernel::errors::{ConfigInvalid, LoadError};
use crate::kernel::paths;
use crate::modules::manifest::infrastructure::manifest_file::{
    ManifestFile, ManifestUnread, find_manifest_file, read_manifest_files,
};
use crate::modules::policy::load::{
    LoadPolicyFileInput, LoadPolicyInput, LoadedPolicy, load_policy,
};
use crate::ports::FileSystem;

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

/// A policy, and the manifest file it was loaded from.
pub struct PolicyFile<'a> {
    pub policy: LoadedPolicy<'a>,
    /// The manifest's absolute path.
    pub config_path: String,
    /// What was read: the value, the positions, and every file that took part. A host that shows
    /// the manifest (the language server) reads it from here rather than again.
    pub read: ManifestFile,
}

/// Why a policy was not loaded, and the manifest as it was read when the refusal came after the
/// read: a host can still place a decode error or a refused rule in it.
pub struct PolicyFileRefused {
    pub error: LoadError,
    pub read: Option<Box<ManifestFile>>,
    /// The manifest's files the read got to, root first, whether or not it was refused there:
    /// what a host watches for the repair. None when no manifest was found.
    pub files: Box<[String]>,
}

impl From<LoadError> for PolicyFileRefused {
    fn from(error: LoadError) -> Self {
        Self {
            error,
            read: None,
            files: Box::default(),
        }
    }
}

impl From<ManifestUnread> for PolicyFileRefused {
    fn from(unread: ManifestUnread) -> Self {
        Self {
            error: unread.error,
            read: None,
            files: unread.files.into(),
        }
    }
}

/// The policy, and the manifest it was read from. Discovery, the read, the screen, the clock and
/// the load fail in that order, as the TypeScript host's do.
pub fn load_policy_file_use_case<'a>(
    input: &LoadPolicyFileInput<'_, 'a>,
) -> Result<PolicyFile<'a>, PolicyFileRefused> {
    let config_path = manifest_path_of(input.file_system, input.repo_root, input.config)
        .map_err(LoadError::from)?;
    let read = read_manifest_files(input.file_system, input.modules, &config_path)?;
    let loaded = (|| {
        if let Some(screen) = input.screen {
            screen(&config_path, &read.files, &read.manifest)?;
        }
        let now = now_of(input.pinned_now, input.clock)
            .map_err(|error| LoadError::Thrown(error.to_string()))?;
        load_policy(&LoadPolicyInput {
            repo_root: input.repo_root,
            config_path: &config_path,
            manifest: &read.manifest,
            locate: read.locate.as_ref(),
            languages: input.languages,
            file_system: input.file_system,
            extensions: input.extensions,
            uninstalled: input.uninstalled,
            now,
        })
    })();
    match loaded {
        Ok(policy) => Ok(PolicyFile {
            policy,
            config_path,
            read,
        }),
        Err(error) => Err(PolicyFileRefused {
            error,
            files: read.files.as_slice().into(),
            read: Some(Box::new(read)),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{LoadPolicyFileInput, PolicyFileRefused, load_policy_file_use_case};
    use crate::testing::FileSystemFake;

    fn load(fs: &FileSystemFake) -> Option<PolicyFileRefused> {
        load_policy_file_use_case(&LoadPolicyFileInput {
            repo_root: "/repo",
            config: None,
            languages: &[],
            file_system: fs,
            modules: None,
            extensions: &[],
            uninstalled: &[],
            screen: None,
            pinned_now: None,
            clock: 0.0,
        })
        .err()
    }

    #[test]
    fn a_manifest_refused_after_its_read_hands_back_what_was_read() {
        let fs = FileSystemFake::new(
            Vec::<String>::new(),
            &[
                (
                    "/repo/architecture.yaml",
                    "resolve: {}\ntree:\n  src/:\n    include: src.yaml\n",
                ),
                ("/repo/src.yaml", "bogus: 1\n"),
            ],
        );
        let refused = load(&fs).unwrap();
        let read = refused.read.unwrap();
        assert_eq!(read.config_path, "/repo/architecture.yaml");
        assert_eq!(read.files.len(), 2);
        assert_eq!(refused.files.as_ref(), read.files);
        assert!(read.locate.is_some());
        assert!(
            refused.error.to_string().contains("bogus"),
            "{}",
            refused.error
        );
    }

    #[test]
    fn a_manifest_refused_as_it_is_read_names_the_files_to_repair() {
        let root = "tree:\n  src/:\n    include: src.yaml\n";
        let files = [
            ("/repo/architecture.yaml", root),
            ("/repo/src.yaml", "a: [\n"),
        ];
        let refused = load(&FileSystemFake::new(Vec::<String>::new(), &files)).unwrap();
        assert!(refused.read.is_none());
        assert_eq!(
            refused.files.as_ref(),
            ["/repo/architecture.yaml", "/repo/src.yaml"]
        );
    }

    #[test]
    fn a_manifest_not_found_has_nothing_read() {
        let refused = load(&FileSystemFake::new(Vec::<String>::new(), &[])).unwrap();
        assert!(refused.read.is_none());
        assert!(refused.files.is_empty());
        assert!(
            refused
                .error
                .to_string()
                .contains("no architecture manifest found")
        );
    }
}
