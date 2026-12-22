//! The disk as the resolver reads it, with each path it asked for, there or not: the files it
//! read (the `tsconfig`s, whatever they extend, and the `package.json`s), and those it only
//! looked for, which are the names it tries for each import.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use unrs_resolver::{FileMetadata, FileSystem, FileSystemOs, ResolveError};

type Paths = Arc<Mutex<BTreeSet<PathBuf>>>;

/// What was asked for so far, shared by the resolvers of one pack.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reads {
    read: Paths,
    sought: Paths,
}

fn note(all: &Paths, path: &Path) {
    let mut all = all.lock().unwrap_or_else(PoisonError::into_inner);
    if !all.contains(path) {
        all.insert(path.to_owned());
    }
}

fn listed(all: &Paths) -> Vec<String> {
    let all = all.lock().unwrap_or_else(PoisonError::into_inner);
    all.iter()
        .map(|one| one.to_string_lossy().into_owned())
        .collect()
}

impl Reads {
    pub(crate) fn files(&self) -> Vec<String> {
        listed(&self.read)
    }

    pub(crate) fn sought(&self) -> Vec<String> {
        listed(&self.sought)
    }
}

pub(super) struct ReadFiles(pub(super) Reads);

impl FileSystem for ReadFiles {
    fn new() -> Self {
        Self(Reads::default())
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        note(&self.0.read, path);
        FileSystem::read(&FileSystemOs, path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        note(&self.0.read, path);
        FileSystemOs::read_to_string(path)
    }

    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        note(&self.0.sought, path);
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
