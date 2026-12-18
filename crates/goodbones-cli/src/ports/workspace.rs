//! The repository the CLI is run in, as the use-cases read it: the walk, the packages under it,
//! and the manifest's bytes. A source file's text is read through the core's `FileSystem`.

use goodbones_core::infrastructure::{PackageRoot, WalkError};
use goodbones_core::modules::policy::domain::report::ManifestIdentity;

pub trait Workspace {
    /// The source files under `roots`, of the loaded languages, sorted (`listSourceFiles`).
    fn source_files(&self, roots: &[String]) -> Result<Vec<String>, WalkError>;
    /// The packages under and above `roots` (`listPackageRoots`).
    fn package_roots(&self, roots: &[String]) -> Result<Vec<PackageRoot>, WalkError>;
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
