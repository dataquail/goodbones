//! The repository on disk, through the core's walker.

use std::path::{Path, PathBuf};

use goodbones_core::infrastructure::{
    PackageRoot, WalkError, list_package_roots, list_source_files,
};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::modules::policy::domain::report::{ManifestIdentity, manifest_identity};
use goodbones_core::ports::Language;
use goodbones_core::ports::file_system::{ReadError, decode_text};

use crate::ports::Workspace;

pub struct WorkspaceLive<'w> {
    repo_root: String,
    languages: &'w [&'w dyn Language],
    collation: &'w Collation,
}

impl<'w> WorkspaceLive<'w> {
    pub fn new(
        repo_root: impl Into<String>,
        languages: &'w [&'w dyn Language],
        collation: &'w Collation,
    ) -> Self {
        Self {
            repo_root: repo_root.into(),
            languages,
            collation,
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        PathBuf::from(paths::resolve(&self.repo_root, path))
    }
}

impl Workspace for WorkspaceLive<'_> {
    fn source_files(&self, roots: &[String]) -> Result<Vec<String>, WalkError> {
        list_source_files(Path::new(&self.repo_root), roots, self.languages, &[])
    }

    fn package_roots(&self, roots: &[String]) -> Result<Vec<PackageRoot>, WalkError> {
        list_package_roots(
            Path::new(&self.repo_root),
            roots,
            self.languages,
            self.collation,
        )
    }

    fn read_source(&self, file: &str) -> Result<String, String> {
        let at = self.at(file);
        std::fs::read(&at)
            .map(|bytes| decode_text(&bytes))
            .map_err(|error| {
                let message = ReadError::of(&error).node_message(&at.to_string_lossy());
                message
                    .strip_prefix("Error: ")
                    .map_or(message.clone(), ToOwned::to_owned)
            })
    }

    fn exists(&self, path: &str) -> bool {
        self.at(path).exists()
    }

    fn is_directory(&self, path: &str) -> bool {
        self.at(path).is_dir()
    }

    fn top_level_folders(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.repo_root) else {
            return Vec::new();
        };
        let mut folders: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.') && self.at(name).is_dir())
            .collect();
        // Node's `readdirSync` answers libuv's `scandir`, sorted bytewise.
        folders.sort_unstable();
        folders
    }

    fn manifest_identity(&self, config_path: &str) -> ManifestIdentity {
        let relative = paths::relative(&self.repo_root, config_path);
        manifest_identity(&relative, std::fs::read(config_path).ok().as_deref())
    }
}
