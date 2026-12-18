//! The repository the CLI is run in, as the use-cases read it: the walk, a source file's text,
//! the packages under the walk, and the manifest's bytes.

use goodbones_core::infrastructure::{PackageRoot, WalkError};
use goodbones_core::modules::policy::domain::report::ManifestIdentity;

pub trait Workspace {
    /// The source files under `roots`, of the loaded languages, sorted (`listSourceFiles`).
    fn source_files(&self, roots: &[String]) -> Result<Vec<String>, WalkError>;
    /// The packages under and above `roots` (`listPackageRoots`).
    fn package_roots(&self, roots: &[String]) -> Result<Vec<PackageRoot>, WalkError>;
    /// A repo-relative file's text, or the message Node's `readFileSync` throws with.
    fn read_source(&self, file: &str) -> Result<String, String>;
    /// Whether a repo-relative or absolute path exists.
    fn exists(&self, path: &str) -> bool;
    /// Whether it is a folder (following links).
    fn is_directory(&self, path: &str) -> bool;
    /// The repository's top-level entries that are folders and do not start with a dot, in the
    /// order `readdirSync` lists them: bytewise.
    fn top_level_folders(&self) -> Vec<String>;
    /// The manifest at the absolute `config_path`, as a report names it.
    fn manifest_identity(&self, config_path: &str) -> ManifestIdentity;
}
