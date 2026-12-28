//! The repository the CLI is run in, as the use-cases read it: the walk, the packages under it,
//! and the manifest's bytes. A source file's text is read through the core's `FileSystem`.

use goodbones_core::kernel::walked::{
    Entries, Link, PackageRoot, Standing, WalkError, WorkspaceProject,
};
use goodbones_core::modules::policy::domain::report::ManifestIdentity;
use goodbones_core::ports::Language;

pub(crate) trait Workspace {
    /// The source files under `roots`, of `languages` (a policy's: the ones it reaches), sorted
    /// (`listSourceFiles`).
    fn source_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<String>, WalkError>;
    /// The files of packs a policy does not reach, less all that git ignores, sorted.
    fn unreached_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<String>, WalkError>;
    /// Every file, whatever its ending, that the strict folders under `roots` may judge, less all that
    /// git ignores. `strict` is a folder above each of them; with none nothing is walked. `is_refused`
    /// says of a folder no walk enters whether it is a finding.
    fn entries(
        &self,
        roots: &[String],
        strict: &[String],
        is_refused: &dyn Fn(&str) -> bool,
    ) -> Result<Entries, WalkError>;
    /// What that walk makes of one file, there or not.
    fn standing(&self, roots: &[String], strict: &[String], file: &str) -> Standing;
    /// [`Workspace::source_files`], widened by the extensions a campaign's scope names.
    fn widened_files(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
        widened: &[String],
    ) -> Result<Vec<String>, WalkError>;
    /// Whether a walk of `roots` takes in a source file, there or not.
    fn walks(&self, languages: &[&dyn Language], roots: &[String], file: &str) -> bool;
    /// The symbolic links such a walk goes through, each with where it leads, repo-relative.
    fn links(&self, roots: &[String]) -> Result<Vec<Link>, WalkError>;
    /// The `.gitignore` files over `roots` that a walk of them reads, absolute, there or not.
    fn gitignores_above(&self, roots: &[String]) -> Vec<String>;
    /// The workspace's projects under `roots` (`listWorkspaceProjects`).
    fn projects(&self, roots: &[String]) -> Result<Vec<WorkspaceProject>, WalkError>;
    /// The packages of `languages` under and above `roots` (`listPackageRoots`).
    fn package_roots(
        &self,
        languages: &[&dyn Language],
        roots: &[String],
    ) -> Result<Vec<PackageRoot>, WalkError>;
    /// Whether a repo-relative or absolute path exists.
    fn exists(&self, path: &str) -> bool;
    /// Whether it is a folder (following links).
    fn is_directory(&self, path: &str) -> bool;
    /// The repository's top-level entries that are folders and do not start with a dot, in the
    /// order `readdirSync` lists them: bytewise.
    fn top_level_folders(&self) -> Result<Vec<String>, WalkError>;
    /// The manifest at the absolute `config_path`, as a report names it.
    fn manifest_identity(&self, config_path: &str) -> ManifestIdentity;
}
