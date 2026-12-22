//! The disk as the resolver reads it, with each file whose text it asked for, there or not: the
//! `tsconfig`s, whatever they extend, and the `package.json`s. That it looks whether a path is
//! there is not kept: it tries a dozen names for each import.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use unrs_resolver::{FileMetadata, FileSystem, FileSystemOs, ResolveError};

/// The files read so far, shared by the resolvers of one pack.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reads(Arc<Mutex<BTreeSet<PathBuf>>>);

impl Reads {
    fn note(&self, path: &Path) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !all.contains(path) {
            all.insert(path.to_owned());
        }
    }

    pub(crate) fn files(&self) -> Vec<String> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.iter()
            .map(|one| one.to_string_lossy().into_owned())
            .collect()
    }
}

pub(super) struct ReadFiles(pub(super) Reads);

impl FileSystem for ReadFiles {
    fn new() -> Self {
        Self(Reads::default())
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.0.note(path);
        FileSystem::read(&FileSystemOs, path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        self.0.note(path);
        FileSystemOs::read_to_string(path)
    }

    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        FileSystemOs::metadata(path)
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        FileSystemOs::symlink_metadata(path)
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, ResolveError> {
        FileSystemOs::read_link(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        FileSystemOs::canonicalize(path)
    }
}
