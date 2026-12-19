//! The files modules are loaded from. Only the loader asks: a module names a sibling, and never
//! reads a file.

use std::time::SystemTime;

use thiserror::Error;

/// What tells one version of a file from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub modified: Option<SystemTime>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ModuleFileError {
    #[error("no such file")]
    NotFound,
    /// A folder, a pipe or a device: reading one could hang.
    #[error("it is not a regular file")]
    NotAFile,
    #[error("it is larger than the {0} MiB a module may be")]
    TooLarge(u64),
    #[error("{0}")]
    Other(String),
}

pub trait ModuleFiles: Send + Sync {
    /// The file's one true path, every symlink in it followed.
    fn real_path(&self, path: &str) -> Result<String, ModuleFileError>;
    /// The path as it is written, and as it reads each time a symlink in it is followed.
    fn names_of(&self, path: &str) -> Vec<String> {
        vec![path.to_owned()]
    }
    /// The text of a regular file of at most `limit` bytes.
    fn read(&self, real: &str, limit: u64) -> Result<String, ModuleFileError>;
    /// `None` when the file cannot be looked at.
    fn stamp(&self, real: &str) -> Option<Stamp>;
}
