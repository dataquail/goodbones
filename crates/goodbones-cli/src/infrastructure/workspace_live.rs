//! The repository on disk, through the core's walker.

#![expect(
    clippy::disallowed_methods,
    reason = "this is the adapter that reads the disk"
)]

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use goodbones_core::infrastructure::walk::list_workspace_projects;
use goodbones_core::infrastructure::{
    gitignores_above, list_entries, list_links, list_package_roots, list_source_files,
    list_unreached_files, standing_of, walks_source_file,
};
use goodbones_core::kernel::ordering::Collation;
use goodbones_core::kernel::paths;
use goodbones_core::kernel::walked::{
    Entries, Link, PackageRoot, Standing, WalkError, WorkspaceProject,
};
use goodbones_core::modules::policy::domain::report::{ManifestIdentity, manifest_identity};
use goodbones_core::ports::Language;

use crate::ports::Workspace;

pub(crate) struct WorkspaceLive<'w> {
    repo_root: String,
    collation: &'w Collation,
    failed_at: RefCell<BTreeSet<String>>,
    entered: RefCell<BTreeSet<String>>,
}

impl<'w> WorkspaceLive<'w> {
    pub(crate) fn new(repo_root: impl Into<String>, collation: &'w Collation) -> Self {
        Self {
            repo_root: repo_root.into(),
            collation,
            failed_at: RefCell::default(),
            entered: RefCell::default(),
        }
    }

    /// The paths a walk ended at, absolute: one that is mended lets it go on.
    pub(crate) fn failed_at(&self) -> BTreeSet<String> {
        self.failed_at.borrow().clone()
    }

    /// The folders where a name that comes or goes may be a file of a strict one, repo-relative.
    pub(crate) fn entered(&self) -> BTreeSet<String> {
        self.entered.borrow().clone()
    }

    fn noted<T>(&self, walked: Result<T, WalkError>) -> Result<T, WalkError> {
        if let Err(error) = &walked {
            self.failed_at.borrow_mut().insert(error.path.clone());
        }
        walked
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
        self.noted(list_source_files(
            Path::new(&self.repo_root),
            roots,
            languages,
            &[],
        ))
    }

    fn unreached_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<String>, WalkError> {
        self.noted(list_unreached_files(
            Path::new(&self.repo_root),
            roots,
            languages,
        ))
    }

    fn entries(
        &self,
        roots: &[String],
        strict: &[String],
        is_refused: &dyn Fn(&str) -> bool,
    ) -> Result<Entries, WalkError> {
        let root = Path::new(&self.repo_root);
        let found = self.noted(list_entries(root, roots, strict, is_refused))?;
        self.entered
            .borrow_mut()
            .extend(found.folders.iter().cloned());
        Ok(found)
    }

    fn standing(&self, roots: &[String], strict: &[String], file: &str) -> Standing {
        standing_of(Path::new(&self.repo_root), roots, strict, file)
    }

    fn widened_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
        widened: &[String],
    ) -> Result<Vec<String>, WalkError> {
        self.noted(list_source_files(
            Path::new(&self.repo_root),
            roots,
            languages,
            widened,
        ))
    }

    fn walks(&self, languages: &[&dyn Language], roots: &[String], file: &str) -> bool {
        walks_source_file(Path::new(&self.repo_root), roots, languages, &[], file)
    }

    fn links(&self, roots: &[String]) -> Result<Vec<Link>, WalkError> {
        self.noted(list_links(Path::new(&self.repo_root), roots))
    }

    fn gitignores_above(&self, roots: &[String]) -> Vec<String> {
        gitignores_above(Path::new(&self.repo_root), roots)
    }

    fn projects(&self, roots: &[String]) -> Result<Vec<WorkspaceProject>, WalkError> {
        self.noted(list_workspace_projects(
            Path::new(&self.repo_root),
            roots,
            self.collation,
        ))
    }

    fn package_roots(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<PackageRoot>, WalkError> {
        self.noted(list_package_roots(
            Path::new(&self.repo_root),
            roots,
            languages,
            self.collation,
        ))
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
