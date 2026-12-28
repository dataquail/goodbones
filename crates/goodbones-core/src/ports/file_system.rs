//! Sibling-parity rules ask whether another file exists, and the loader reads the manifest, its
//! includes and the baseline. A port keeps each testable without a tree on disk.

/// The repository's files, by repo-relative path (or, for the manifest reader, any path the
/// host hands in).
pub trait FileSystem {
    fn exists(&self, path: &str) -> bool;
    /// Whether a file is there by that very name. A folder is none, and neither is a file whose name
    /// has other capitals, also on a disk that takes the two for one.
    fn is_file(&self, path: &str) -> bool;
    /// The file's text, decoded as Node's `readFileSync(path, "utf8")` decodes it (see
    /// [`decode_text`](crate::kernel::js_text::decode_text)), or why it could not be read.
    fn read_text(&self, path: &str) -> Result<String, ReadError>;
    /// The names in a folder, sorted. Empty when the folder is absent.
    fn list(&self, dir: &str) -> Vec<String>;
    /// Whether the path is itself a symbolic link, which a walk must not follow: a link may lead
    /// back to a folder above it. `false` where the tree tells no link from what it names.
    fn is_link(&self, _path: &str) -> bool {
        false
    }
    /// The path with the symbolic links in it followed, so that two names of one file are equal.
    /// The path as it is where that is unknown, or leads out of the repository.
    fn real_path(&self, path: &str) -> String {
        path.to_owned()
    }
}

/// Why a file could not be read. The manifest reader words it as Node's `String(error)` for
/// `readFileSync`, which the TypeScript reader puts in its refusal (see [`ReadError::node_message`]).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    #[error("no such file or directory")]
    NotFound,
    #[error("permission denied")]
    PermissionDenied,
    #[error("illegal operation on a directory")]
    IsADirectory,
    /// A failure Node names by its code, in Node's words (`getSystemErrorMap`): `ENOTDIR`,
    /// `ELOOP` and their like, so both engines give one reason.
    #[error("{description}")]
    Coded {
        code: &'static str,
        description: &'static str,
    },
    /// Any other failure, with the system's own words.
    #[error("{0}")]
    Other(String),
}

impl ReadError {
    /// The kind of an I/O error, as a live adapter reports it.
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`io::ErrorKind` is `#[non_exhaustive]`, so a match on it cannot list every kind"
    )]
    pub fn of(error: &std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            std::io::ErrorKind::IsADirectory => Self::IsADirectory,
            kind => Self::coded(kind).map_or_else(
                || Self::Other(error.to_string()),
                |(code, description)| Self::Coded { code, description },
            ),
        }
    }

    /// Node's code and words for the kinds it names that a read meets. `FilesystemLoop` is not
    /// a stable kind, so it is matched by name.
    #[expect(
        clippy::wildcard_enum_match_arm,
        reason = "`io::ErrorKind` is `#[non_exhaustive]`, so a match on it cannot list every kind"
    )]
    fn coded(kind: std::io::ErrorKind) -> Option<(&'static str, &'static str)> {
        use std::io::ErrorKind;
        match kind {
            ErrorKind::NotADirectory => Some(("ENOTDIR", "not a directory")),
            ErrorKind::InvalidFilename => Some(("ENAMETOOLONG", "name too long")),
            ErrorKind::ResourceBusy => Some(("EBUSY", "resource busy or locked")),
            ErrorKind::ExecutableFileBusy => Some(("ETXTBSY", "text file is busy")),
            ErrorKind::ReadOnlyFilesystem => Some(("EROFS", "read-only file system")),
            _ if format!("{kind:?}") == "FilesystemLoop" => {
                Some(("ELOOP", "too many symbolic links encountered"))
            }
            _ => None,
        }
    }

    /// `String(error)` for Node's `readFileSync(path)`, the path as it was handed in.
    pub fn node_message(&self, path: &str) -> String {
        match self {
            Self::NotFound => format!("Error: ENOENT: no such file or directory, open '{path}'"),
            Self::PermissionDenied => format!("Error: EACCES: permission denied, open '{path}'"),
            Self::IsADirectory => {
                "Error: EISDIR: illegal operation on a directory, read".to_owned()
            }
            Self::Coded { code, description } => {
                format!("Error: {code}: {description}, open '{path}'")
            }
            Self::Other(message) => format!("Error: {message}"),
        }
    }
}
