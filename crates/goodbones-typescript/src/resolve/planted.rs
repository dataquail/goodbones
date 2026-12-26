//! The disk as the resolver sees it, with files planted over it in memory: it reads past the
//! `FileSystem` port, so what `test` plants is handed to it on its own.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use unrs_resolver::{FileMetadata, FileSystem, FileSystemOs, ResolveError};

#[derive(Debug, Default)]
struct Layer {
    root: PathBuf,
    /// The root with no link in its path, by which the resolver knows a file it reached by one.
    real_root: PathBuf,
    /// By absolute path: the text, or `None` for a file that is not there.
    files: BTreeMap<PathBuf, Option<String>>,
    /// Every name on the way to one: a path that ends in none of them is the disk's own.
    names: BTreeSet<OsString>,
    /// There is nothing but what is planted.
    alone: bool,
}

/// Files planted over a repository, `None` for one that is taken away. The default plants none.
#[derive(Debug, Clone, Default)]
pub struct Planted(Arc<Layer>);

/// What a planted path is.
enum At<'l> {
    File(&'l str),
    Removed,
    /// A folder that a planted file is in.
    Folder,
}

fn absent() -> io::Error {
    io::Error::from(io::ErrorKind::NotFound)
}

impl Planted {
    /// `files` by their paths from `root`, which is absolute. `alone`, the disk is not read at all.
    pub fn new(root: &str, files: &BTreeMap<String, Option<String>>, alone: bool) -> Self {
        let root = PathBuf::from(root);
        let names = files.keys().flat_map(|one| Path::new(one).iter());
        Self(Arc::new(Layer {
            real_root: FileSystemOs::canonicalize(&root).unwrap_or_else(|_| root.clone()),
            names: names.map(OsStr::to_owned).collect(),
            files: files
                .iter()
                .map(|(path, text)| (root.join(path), text.clone()))
                .collect(),
            root,
            alone,
        }))
    }

    fn known(&self, path: &Path) -> Option<At<'_>> {
        if let Some(text) = self.0.files.get(path) {
            return Some(text.as_deref().map_or(At::Removed, At::File));
        }
        let mut beneath = self.0.files.range(path.to_owned()..);
        beneath
            .by_ref()
            .take_while(|(one, _)| one.starts_with(path))
            .any(|(_, text)| text.is_some())
            .then_some(At::Folder)
    }

    /// What is planted at a path, also at one that goes there through a link on the disk.
    fn at(&self, path: &Path) -> Option<At<'_>> {
        if self.0.files.is_empty() {
            return None;
        }
        let is_named = path
            .file_name()
            .is_some_and(|name| self.0.names.contains(name));
        let is_link = || {
            !self.0.alone
                && FileSystemOs::symlink_metadata(path).is_ok_and(FileMetadata::is_symlink)
        };
        if !is_named && !is_link() {
            return None;
        }
        self.known(path).or_else(|| {
            let real = self.real(path)?;
            let rest = real.strip_prefix(&self.0.real_root).ok()?;
            self.known(&self.0.root.join(rest))
        })
    }

    /// The path with the links in the part of it that the disk has followed.
    fn real(&self, path: &Path) -> Option<PathBuf> {
        if self.0.alone {
            return Some(path.to_owned());
        }
        path.ancestors().find_map(|folder| {
            let real = FileSystemOs::canonicalize(folder).ok()?;
            Some(real.join(path.strip_prefix(folder).ok()?))
        })
    }

    fn disk<T>(&self, read: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        if self.0.alone { Err(absent()) } else { read() }
    }

    fn metadata_or(
        &self,
        path: &Path,
        read: fn(&Path) -> io::Result<FileMetadata>,
    ) -> io::Result<FileMetadata> {
        match self.at(path) {
            Some(At::File(_)) => Ok(FileMetadata::new(true, false, false)),
            Some(At::Removed) => Err(absent()),
            Some(At::Folder) => {
                let there = self.disk(|| read(path));
                Ok(there.unwrap_or_else(|_| FileMetadata::new(false, true, false)))
            }
            None => self.disk(|| read(path)),
        }
    }
}

impl FileSystem for Planted {
    fn new() -> Self {
        Self::default()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.at(path) {
            Some(At::File(text)) => Ok(text.as_bytes().to_vec()),
            Some(At::Removed) => Err(absent()),
            Some(At::Folder) | None => self.disk(|| FileSystem::read(&FileSystemOs, path)),
        }
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        match self.at(path) {
            Some(At::File(text)) => Ok(text.to_owned()),
            Some(At::Removed) => Err(absent()),
            Some(At::Folder) | None => self.disk(|| FileSystemOs::read_to_string(path)),
        }
    }

    fn metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        self.metadata_or(path, FileSystemOs::metadata)
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<FileMetadata> {
        self.metadata_or(path, FileSystemOs::symlink_metadata)
    }

    fn read_link(&self, path: &Path) -> Result<PathBuf, ResolveError> {
        if self.0.alone {
            return Err(ResolveError::from(absent()));
        }
        FileSystemOs::read_link(path)
    }

    fn canonicalize(&self, path: &Path) -> io::Result<PathBuf> {
        match self.at(path) {
            Some(At::Removed) => Err(absent()),
            Some(At::File(_) | At::Folder) => self.real(path).ok_or_else(absent),
            None => self.disk(|| FileSystemOs::canonicalize(path)),
        }
    }
}
