//! What a walk of the repository answers: the values a host's port speaks, which the walker
//! (`infrastructure::walk`) makes.

/// Folders no policy is written about and no linter visits: a package store, build output, the
/// VCS and a coverage report are never the architecture.
const SKIPPED: [&str; 7] = [
    "node_modules",
    "build",
    "dist",
    ".next",
    ".git",
    "storybook-static",
    "coverage",
];

/// Whether a path has a folder in it the walk never enters (a package store, build output, the
/// VCS, a coverage report).
pub fn is_never_walked(path: &str) -> bool {
    path.split('/').any(|one| SKIPPED.contains(&one))
}

/// What a walk finds that is no folder, whatever its kind: what a strict folder judges.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    /// Repo-relative with forward slashes.
    pub path: String,
    /// It is a folder no walk enters ([`is_never_walked`]), with something in it that git does not
    /// leave out.
    pub unentered: bool,
}

/// What a walk for strict folders found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entries {
    pub found: Vec<Entry>,
    /// The folders it listed: a name that comes to one may be an entry.
    pub folders: Vec<String>,
}

/// What a walk makes of a path that may be an [`Entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    Entry(Entry),
    /// A `.gitignore` names it, or a folder it is in.
    Ignored,
    /// Under no root, in a `.git`, or behind a link, which no such walk follows.
    Outside,
}

/// A symbolic link a walk goes through, and where it leads, both repo-relative.
pub type Link = (String, String);

/// A folder the walk could not read, in the words Node's `fs` throws with, since that is what
/// the TypeScript bin prints.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {description}, {syscall} '{path}'")]
pub struct WalkError {
    pub code: String,
    pub description: String,
    pub syscall: String,
    pub path: String,
}

impl WalkError {
    /// An I/O error of `syscall` on `path`, as Node words it.
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`io::ErrorKind` is `#[non_exhaustive]`, so a match on it cannot list every kind"
    )]
    pub fn of(error: &std::io::Error, syscall: &str, path: &str) -> Self {
        let (code, description) = match error.kind() {
            std::io::ErrorKind::NotFound => ("ENOENT", "no such file or directory".to_owned()),
            std::io::ErrorKind::PermissionDenied => ("EACCES", "permission denied".to_owned()),
            std::io::ErrorKind::NotADirectory => ("ENOTDIR", "not a directory".to_owned()),
            _ => ("EIO", error.to_string()),
        };
        Self {
            code: code.to_owned(),
            description,
            syscall: syscall.to_owned(),
            path: path.to_owned(),
        }
    }
}

/// A workspace project, for an `nx` perimeter: its name and its folder, repo-relative.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceProject {
    pub name: String,
    pub root: String,
}

/// A package `infer` found: a folder holding one of the languages' marker files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRoot {
    /// Repo-relative with forward slashes; `""` is the repository itself.
    pub root: String,
    /// The package's source folder, repo-relative, when one of the languages' `source_roots`
    /// exists under it; `None` when its source sits at the root.
    pub source: Option<String>,
}
