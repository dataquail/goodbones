//! Sibling-parity rules ask whether another file exists, and the loader reads the manifest, its
//! includes and the baseline. A port keeps each testable without a tree on disk.

/// The repository's files, by repo-relative path (or, for the manifest reader, any path the
/// host hands in).
pub trait FileSystem {
    fn exists(&self, path: &str) -> bool;
    /// The file's text, decoded as Node's `readFileSync(path, "utf8")` decodes it (see
    /// [`decode_text`]), or why it could not be read.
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
    /// Any other failure, with the system's own words.
    #[error("{0}")]
    Other(String),
}

impl ReadError {
    /// The kind of an I/O error, as a live adapter reports it.
    pub fn of(error: &std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => Self::NotFound,
            std::io::ErrorKind::PermissionDenied => Self::PermissionDenied,
            std::io::ErrorKind::IsADirectory => Self::IsADirectory,
            _ => Self::Other(error.to_string()),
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
            Self::Other(message) => format!("Error: {message}"),
        }
    }
}

/// A file's bytes as Node's `"utf8"` decoding reads them: what is not UTF-8 becomes U+FFFD, a
/// replacement per maximal invalid subpart, as WHATWG decoding and `from_utf8_lossy` both do.
pub fn decode_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}
