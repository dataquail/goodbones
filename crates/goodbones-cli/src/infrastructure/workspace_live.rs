//! The repository on disk, through the core's walker.

#![expect(
    clippy::disallowed_methods,
    reason = "this is the adapter that reads the disk"
)]

use std::path::{Path, PathBuf};

use goodbones_core::infrastructure::walk::list_workspace_projects;
use goodbones_core::infrastructure::{list_package_roots, list_source_files};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::walked::{PackageRoot, WalkError, WorkspaceProject};
use goodbones_core::modules::policy::domain::report::{ManifestIdentity, manifest_identity};
use goodbones_core::ports::Language;

use crate::ports::Workspace;

pub(crate) struct WorkspaceLive<'w> {
    repo_root: String,
    collation: &'w Collation,
}

impl<'w> WorkspaceLive<'w> {
    pub(crate) fn new(repo_root: impl Into<String>, collation: &'w Collation) -> Self {
        Self {
            repo_root: repo_root.into(),
            collation,
        }
    }

    fn at(&self, path: &str) -> PathBuf {
        PathBuf::from(paths::resolve(&self.repo_root, path))
    }
}

impl Workspace for WorkspaceLive<'_> {
    fn source_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<String>, WalkError> {
        list_source_files(Path::new(&self.repo_root), roots, languages, &[])
    }

    fn widened_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
        widened: &[String],
    ) -> Result<Vec<String>, WalkError> {
        list_source_files(Path::new(&self.repo_root), roots, languages, widened)
    }

    fn projects(&self, roots: &[String]) -> Result<Vec<WorkspaceProject>, WalkError> {
        list_workspace_projects(Path::new(&self.repo_root), roots, self.collation)
    }

    fn package_roots(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<PackageRoot>, WalkError> {
        list_package_roots(Path::new(&self.repo_root), roots, languages, self.collation)
    }

    fn exists(&self, path: &str) -> bool {
        self.at(path).exists()
    }

    fn is_directory(&self, path: &str) -> bool {
        self.at(path).is_dir()
    }

    fn top_level_folders(&self) -> Result<Vec<String>, WalkError> {
        let entries = std::fs::read_dir(&self.repo_root)
            .map_err(|error| WalkError::of(&error, "scandir", &self.repo_root))?;
        let mut folders: Vec<String> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with('.') && self.at(name).is_dir())
            .collect();
        // Node's `readdirSync` answers libuv's `scandir`, sorted bytewise.
        folders.sort_unstable();
        Ok(folders)
    }

    fn manifest_identity(&self, config_path: &str) -> ManifestIdentity {
        let relative = paths::relative(&self.repo_root, config_path);
        manifest_identity(&relative, std::fs::read(config_path).ok().as_deref())
    }
}
